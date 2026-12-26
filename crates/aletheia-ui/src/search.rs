//! Pure text-matching engine behind every "find in this note" / "find in
//! this file" bar in the app (the note editor's in-note find, and the
//! text editor window's find bar — see `widgets::find_bar`
//! for the shared GTK widget and `editor::mod` / `mdfile` for the two
//! places it is wired up).
//!
//! Deliberately has **no GTK dependency**: it works on plain `&str` and
//! returns *character* offsets (matching `gtk::TextIter::offset()`, which
//! counts chars, not bytes), so callers can map a [`Match`] straight onto
//! `TextBuffer::iter_at_offset` without any byte/char bookkeeping of their
//! own.

/// Toggle state for a find bar.
///
/// Case modes (pick at most one; none = `i`, plain case-insensitive):
/// - `case_sensitive` (`Aa`): exact case of the query.
/// - `upper_only` (`U`): matches only where the found text is ALL CAPS.
/// - `lower_only` (`l`): matches only where the found text is all lowercase.
///
/// Boundary modes (pick at most one; none = match anywhere):
/// - `whole_word` (`W`): the match must stand alone. At each end, if the
///   query's edge character is a letter/digit/`_`, the neighbour must not be
///   one; if the edge is a symbol (`#`, `*`, …) the neighbour must not be the
///   *same* symbol. So `##` finds a lone `##` but not the start of `###`.
/// - `spaced` (`WW`): the match must have whitespace (or the start/end of the
///   text) directly on both sides.
///
/// Other:
/// - `regex`: the query is a regular expression; `^` / `$` match at each line,
///   and the boundary modes still apply to what it matches.
/// - `any` (`All`): ignore the boundary modes and `regex`; a bare literal
///   substring search, so `hello` is found inside any junk around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub upper_only: bool,
    pub lower_only: bool,
    pub whole_word: bool,
    pub spaced: bool,
    pub regex: bool,
    pub any: bool,
}

/// A match as `(start, end)` **character** offsets into the searched text.
pub type Match = (i32, i32);

/// Hard cap on stored matches (8 bytes each). Past this the find bar shows
/// "N+" instead of growing without bound on a query like `e` in a huge file.
pub const MAX_MATCHES: usize = 2_000_000;

/// Find every non-overlapping occurrence of `query` in `text` under
/// `opts`. Returns `Err(message)` only when `regex` is on and the pattern
/// fails to compile (so the caller can show "Invalid pattern" instead of
/// silently finding nothing).
///
/// Everything goes through the `regex` crate (the engine ripgrep itself is
/// built on: SIMD literal prefilters, no backtracking blow-ups). Literal
/// queries are escaped into a pattern; whole-word is checked on the match's
/// two neighbouring characters only. Character offsets are produced
/// incrementally while scanning, so no per-byte or per-char side table is
/// ever allocated (the old implementation copied the text into a
/// `Vec<char>`, 4 bytes per character).
pub fn find_matches(text: &str, query: &str, opts: &SearchOptions) -> Result<Vec<Match>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let matcher = Matcher::new(query, opts)?;
    let mut out: Vec<Match> = Vec::new();
    // `(byte, char)` position of the end of the previous match: the next
    // match's char offset is that plus the chars in between.
    let (mut last_byte, mut last_char) = (0usize, 0i32);
    matcher.each(text, |s, e| {
        let cs = last_char + text[last_byte..s].chars().count() as i32;
        let ce = cs + text[s..e].chars().count() as i32;
        out.push((cs, ce));
        last_byte = e;
        last_char = ce;
        out.len() < MAX_MATCHES
    });
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Boundary {
    None,
    Word,
    Spaced,
}

/// A compiled query. `Send + Sync`, so a worker thread can run it over a
/// huge file block by block (see `texteditor::doc` Replace All on disk).
pub struct Matcher {
    re: regex::Regex,
    boundary: Boundary,
    upper_only: bool,
    lower_only: bool,
}

impl Matcher {
    pub fn new(query: &str, opts: &SearchOptions) -> Result<Self, String> {
        let regex_mode = opts.regex && !opts.any;
        let pattern = if regex_mode {
            query.to_string()
        } else {
            regex::escape(query)
        };
        // U / l need to see the text in whatever case it has, so they match
        // case-insensitively and filter afterwards.
        let re = regex::RegexBuilder::new(&pattern)
            .case_insensitive(!opts.case_sensitive)
            // `^` / `$` mean start / end of a line (CRLF files too).
            .multi_line(regex_mode)
            .crlf(regex_mode)
            .build()
            .map_err(|e| e.to_string())?;
        let boundary = if opts.any {
            Boundary::None
        } else if opts.spaced {
            Boundary::Spaced
        } else if opts.whole_word {
            Boundary::Word
        } else {
            Boundary::None
        };
        Ok(Self {
            re,
            boundary,
            upper_only: opts.upper_only && !opts.case_sensitive,
            lower_only: opts.lower_only && !opts.case_sensitive && !opts.upper_only,
        })
    }

    fn accepts(&self, text: &str, s: usize, e: usize) -> bool {
        let found = &text[s..e];
        if self.upper_only && found.chars().any(char::is_lowercase) {
            return false;
        }
        if self.lower_only && found.chars().any(char::is_uppercase) {
            return false;
        }
        let (Some(first), Some(last)) = (found.chars().next(), found.chars().next_back()) else {
            return false;
        };
        let before = text[..s].chars().next_back();
        let after = text[e..].chars().next();
        match self.boundary {
            Boundary::None => true,
            Boundary::Spaced => {
                before.map_or(true, char::is_whitespace) && after.map_or(true, char::is_whitespace)
            }
            Boundary::Word => edge_ok(first, before) && edge_ok(last, after),
        }
    }

    /// Calls `f(start_byte, end_byte)` for every non-overlapping match, in
    /// order, until `f` returns `false`.
    pub fn each(&self, text: &str, mut f: impl FnMut(usize, usize) -> bool) {
        let mut pos = 0usize;
        while pos <= text.len() {
            let Some(m) = self.re.find_at(text, pos) else {
                break;
            };
            let (s, e) = (m.start(), m.end());
            if s == e {
                // Zero-width (e.g. `a*`): nothing useful; step one char.
                if e >= text.len() {
                    break;
                }
                pos = next_char_boundary(text, e);
                continue;
            }
            if !self.accepts(text, s, e) {
                pos = next_char_boundary(text, s);
                continue;
            }
            if !f(s, e) {
                break;
            }
            pos = e;
        }
    }

    /// `text` with every match replaced by `replacement` (literal), plus the
    /// number of replacements; `None` when nothing matched (so callers can
    /// write the original bytes without allocating).
    pub fn replace_all(&self, text: &str, replacement: &str) -> Option<(String, usize)> {
        let mut out = String::new();
        let (mut last, mut n) = (0usize, 0usize);
        self.each(text, |s, e| {
            if n == 0 {
                out.reserve(text.len());
            }
            out.push_str(&text[last..s]);
            out.push_str(replacement);
            last = e;
            n += 1;
            true
        });
        if n == 0 {
            return None;
        }
        out.push_str(&text[last..]);
        Some((out, n))
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whole-word check for one end of a match. `edge` is the match's own
/// outermost character, `neighbour` the character just outside it.
fn edge_ok(edge: char, neighbour: Option<char>) -> bool {
    match neighbour {
        None => true,
        Some(n) if is_word_char(edge) => !is_word_char(n),
        // Symbol edge: a run of the same symbol is not "standalone".
        Some(n) => n != edge,
    }
}

/// Byte index of the char boundary after `i` (or `text.len()`).
fn next_char_boundary(text: &str, i: usize) -> usize {
    match text[i..].chars().next() {
        Some(c) => i + c.len_utf8(),
        None => text.len() + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_substring_ignores_surrounding_punctuation() {
        let text = "/`~..*';][]\\.,fr4634rHello8`1845*``2`./'';;.';][]";
        let opts = SearchOptions::default();
        let matches = find_matches(text, "hello", &opts).unwrap();
        assert_eq!(matches.len(), 1);
        let (s, e) = matches[0];
        let found: String = text
            .chars()
            .skip(s as usize)
            .take((e - s) as usize)
            .collect();
        assert_eq!(found.to_lowercase(), "hello");
    }

    #[test]
    fn any_mode_overrides_whole_word_and_regex() {
        let text = "xHelloy";
        let opts = SearchOptions {
            whole_word: true,
            regex: true,
            any: true,
            ..Default::default()
        };
        // Whole-word would reject this (letters on both sides) and regex
        // would try to compile "hello" as a pattern (which would also
        // match, but for the wrong reason) — `any` should just do a
        // literal substring search.
        let matches = find_matches(text, "hello", &opts).unwrap();
        assert_eq!(matches.len(), 1);
    }

    #[test]
    fn whole_word_rejects_partial_matches() {
        let text = "shelloworld hello";
        let opts = SearchOptions {
            whole_word: true,
            ..Default::default()
        };
        let matches = find_matches(text, "hello", &opts).unwrap();
        assert_eq!(matches.len(), 1);
    }

    #[test]
    fn case_sensitive_toggle() {
        let text = "Hello hello";
        let opts = SearchOptions {
            case_sensitive: true,
            ..Default::default()
        };
        let matches = find_matches(text, "hello", &opts).unwrap();
        assert_eq!(matches.len(), 1);
    }

    #[test]
    fn regex_mode() {
        let text = "foo123 bar456";
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        let matches = find_matches(text, r"\d+", &opts).unwrap();
        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn char_offsets_are_chars_not_bytes() {
        // Multi-byte chars before and between matches.
        let text = "héllo → héllo";
        let m = find_matches(text, "héllo", &SearchOptions::default()).unwrap();
        assert_eq!(m, vec![(0, 5), (8, 13)]);
    }

    #[test]
    fn whole_word_retries_after_a_rejected_match() {
        let m = find_matches(
            "aaa a",
            "a",
            &SearchOptions {
                whole_word: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(m, vec![(4, 5)]);
    }

    #[test]
    fn matcher_replace_all_is_literal_and_counts() {
        let m = Matcher::new("a.b", &SearchOptions::default()).unwrap();
        let (out, n) = m.replace_all("a.b axb a.B", "$1").unwrap();
        assert_eq!((out.as_str(), n), ("$1 axb $1", 2));
        assert!(m.replace_all("nothing", "x").is_none());
    }

    #[test]
    fn regex_anchors_work_on_every_line() {
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        let m = find_matches("ab\r\nab\nab", "^ab$", &opts).unwrap();
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn whole_word_applies_to_regex() {
        let opts = SearchOptions {
            regex: true,
            whole_word: true,
            ..Default::default()
        };
        let m = find_matches("cat concat cot", "c.t", &opts).unwrap();
        assert_eq!(m, vec![(0, 3), (11, 14)]);
    }

    #[test]
    fn invalid_regex_reports_error() {
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        assert!(find_matches("abc", "(", &opts).is_err());
    }

    #[test]
    fn symbol_whole_word_rejects_longer_runs() {
        let opts = SearchOptions {
            whole_word: true,
            ..Default::default()
        };
        let text = "## one\n### two\n#### three\n## four";
        let m = find_matches(text, "##", &opts).unwrap();
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn spaced_needs_whitespace_on_both_sides() {
        let opts = SearchOptions {
            spaced: true,
            ..Default::default()
        };
        let m = find_matches("a ## b ##c (##) ##", "##", &opts).unwrap();
        assert_eq!(m, vec![(2, 4), (16, 18)]);
    }

    #[test]
    fn upper_and_lower_only() {
        let text = "HELLO Hello hello";
        let up = SearchOptions {
            upper_only: true,
            ..Default::default()
        };
        let lo = SearchOptions {
            lower_only: true,
            ..Default::default()
        };
        assert_eq!(find_matches(text, "hello", &up).unwrap(), vec![(0, 5)]);
        assert_eq!(find_matches(text, "hello", &lo).unwrap(), vec![(12, 17)]);
    }
}

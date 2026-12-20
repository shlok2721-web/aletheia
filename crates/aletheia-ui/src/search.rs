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

/// Toggle state for a find bar. The four toggles compose as follows:
///
/// - Nothing on: a plain, case-*insensitive* substring search. This is
///   already enough to find `hello` inside a wall of punctuation like
///   `` fr4634rHello8`1845*``2`./'' `` — a substring match doesn't care
///   what surrounds it.
/// - `case_sensitive`: the above, but requiring exact case.
/// - `whole_word`: the match must not be touching a word character
///   (letter/digit/`_`) on either side.
/// - `regex`: the query is a regular expression instead of literal text.
/// - `any`: an explicit "just find it, ignore the other toggles" mode —
///   forces a bare literal substring search regardless of what
///   `whole_word`/`regex` are set to. This is what makes "search for
///   `hello` no matter what regex-looking junk surrounds it" a one-click
///   guarantee rather than something the person has to remember to turn
///   the other toggles off for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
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

/// A compiled query. `Send + Sync`, so a worker thread can run it over a
/// huge file block by block (see `texteditor::doc` Replace All on disk).
pub struct Matcher {
    re: regex::Regex,
    whole_word: bool,
}

impl Matcher {
    pub fn new(query: &str, opts: &SearchOptions) -> Result<Self, String> {
        let regex_mode = opts.regex && !opts.any;
        let pattern = if regex_mode {
            query.to_string()
        } else {
            regex::escape(query)
        };
        let re = regex::RegexBuilder::new(&pattern)
            .case_insensitive(!opts.case_sensitive)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            re,
            whole_word: opts.whole_word && !opts.any && !regex_mode,
        })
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
            if self.whole_word {
                let before_ok = text[..s]
                    .chars()
                    .next_back()
                    .map_or(true, |c| !is_word_char(c));
                let after_ok = text[e..].chars().next().map_or(true, |c| !is_word_char(c));
                if !(before_ok && after_ok) {
                    pos = next_char_boundary(text, s);
                    continue;
                }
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
    fn invalid_regex_reports_error() {
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        assert!(find_matches("abc", "(", &opts).is_err());
    }
}

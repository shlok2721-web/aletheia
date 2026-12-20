//! Pure text-matching engine behind every "find in this note" / "find in
//! this file" bar in the app (the note editor's in-note find, and the
//! stand-alone Markdown file viewer's find bar — see `widgets::find_bar`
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

/// Find every non-overlapping occurrence of `query` in `text` under
/// `opts`. Returns `Err(message)` only when `regex` is on and the pattern
/// fails to compile (so the caller can show "Invalid pattern" instead of
/// silently finding nothing).
pub fn find_matches(text: &str, query: &str, opts: &SearchOptions) -> Result<Vec<Match>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    if opts.regex && !opts.any {
        return find_regex(text, query, opts.case_sensitive);
    }
    Ok(find_literal(
        text,
        query,
        opts.case_sensitive,
        opts.whole_word && !opts.any,
    ))
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn find_literal(text: &str, query: &str, case_sensitive: bool, whole_word: bool) -> Vec<Match> {
    let chars: Vec<char> = text.chars().collect();
    let qchars: Vec<char> = query.chars().collect();
    let n = chars.len();
    let m = qchars.len();
    if m == 0 || n < m {
        return Vec::new();
    }
    let chars_eq = |a: char, b: char| {
        if case_sensitive {
            a == b
        } else {
            // `to_lowercase()` returns an iterator (some chars expand to
            // more than one lowercase codepoint); comparing the iterators
            // is the correct Unicode-aware case fold, a plain
            // `to_ascii_lowercase` would miss non-ASCII letters.
            a.to_lowercase().eq(b.to_lowercase())
        }
    };

    let mut out = Vec::new();
    let mut i = 0usize;
    while i + m <= n {
        let mut matched = true;
        for j in 0..m {
            if !chars_eq(chars[i + j], qchars[j]) {
                matched = false;
                break;
            }
        }
        if matched && whole_word {
            let before_ok = i == 0 || !is_word_char(chars[i - 1]);
            let after_ok = i + m == n || !is_word_char(chars[i + m]);
            matched = before_ok && after_ok;
        }
        if matched {
            out.push((i as i32, (i + m) as i32));
            i += m; // non-overlapping
        } else {
            i += 1;
        }
    }
    out
}

fn find_regex(text: &str, pattern: &str, case_sensitive: bool) -> Result<Vec<Match>, String> {
    let built = if case_sensitive {
        pattern.to_string()
    } else {
        format!("(?i){pattern}")
    };
    let re = regex::Regex::new(&built).map_err(|e| e.to_string())?;

    // Byte offset -> char offset, built once, so every `Match` below can
    // be a cheap array lookup instead of re-walking the string.
    let mut byte_to_char = vec![0i32; text.len() + 1];
    let mut count = 0i32;
    for (b, _ch) in text.char_indices() {
        byte_to_char[b] = count;
        count += 1;
    }
    byte_to_char[text.len()] = count;

    let mut out = Vec::new();
    for m in re.find_iter(text) {
        // An empty match (e.g. pattern `a*` against text with no `a`s)
        // would otherwise produce an infinite-looking wall of zero-width
        // matches at every position; skip those, there is nothing useful
        // to highlight or jump to.
        if m.start() == m.end() {
            continue;
        }
        out.push((byte_to_char[m.start()], byte_to_char[m.end()]));
    }
    Ok(out)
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
    fn invalid_regex_reports_error() {
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        assert!(find_matches("abc", "(", &opts).is_err());
    }
}

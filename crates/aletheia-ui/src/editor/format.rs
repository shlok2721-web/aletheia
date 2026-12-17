//! Pure text helpers for the source editor (no GTK): list-prefix parsing
//! for "press Enter to continue the list", and cursor-context detection
//! for the toolbar's active states. Kept GTK-free so they are trivially
//! unit-testable.

/// A Markdown list prefix at the start of a source line.
#[derive(Debug, PartialEq, Eq)]
pub struct ListPrefix {
    /// Leading whitespace, copied verbatim to continuation lines.
    pub indent: String,
    /// `"- "`, `"* "`, `"+ "` or `"12. "` / `"3) "`.
    pub marker: String,
    /// `Some` for `- [ ]` / `- [x]` task items (value = checked).
    pub task: Option<bool>,
    /// Text after the marker (and task box).
    pub content: String,
}

impl ListPrefix {
    /// Marker for the *next* line: bullets repeat, numbers increment, task
    /// items start unchecked.
    pub fn next_marker(&self) -> String {
        let base = if let Some(split) = self.marker.find(|c: char| c == '.' || c == ')') {
            match self.marker[..split].parse::<u64>() {
                Ok(n) => format!("{}{} ", n + 1, &self.marker[split..split + 1]),
                Err(_) => self.marker.clone(),
            }
        } else {
            self.marker.clone()
        };
        if self.task.is_some() {
            format!("{base}[ ] ")
        } else {
            base
        }
    }
}

pub fn parse_list_prefix(line: &str) -> Option<ListPrefix> {
    let trimmed = line.trim_start_matches(|c: char| c == ' ' || c == '\t');
    let indent = line[..line.len() - trimmed.len()].to_string();

    let bullet = ["- ", "* ", "+ "].into_iter().find(|m| trimmed.starts_with(*m));
    let (marker, rest): (String, &str) = if let Some(m) = bullet {
        (m.to_string(), &trimmed[2..])
    } else {
        let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() || digits.len() > 9 {
            return None;
        }
        let after = &trimmed[digits.len()..];
        let sep = after.chars().next()?;
        if sep != '.' && sep != ')' {
            return None;
        }
        let rest = after[1..].strip_prefix(' ')?;
        (format!("{digits}{sep} "), rest)
    };

    let (task, content) = if let Some(r) = rest.strip_prefix("[ ] ") {
        (Some(false), r)
    } else if let Some(r) = rest.strip_prefix("[x] ").or_else(|| rest.strip_prefix("[X] ")) {
        (Some(true), r)
    } else {
        (None, rest)
    };

    Some(ListPrefix {
        indent,
        marker,
        task,
        content: content.to_string(),
    })
}

/// Heading level (1-6) of an ATX heading line, 0 if not a heading.
pub fn heading_level(line: &str) -> usize {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        hashes
    } else {
        0
    }
}

/// Is the caret (a char column inside `line`) between an opening and a
/// closing `delim` on this line? E.g. `**bo|ld**` for `"**"`.
pub fn inside_delimited(line: &str, col: usize, delim: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let col = col.min(chars.len());
    let mut text: String = chars.iter().collect();
    if delim == "*" {
        // Blank out `**` pairs so bold markers don't count as italic ones.
        text = text.replace("**", "  ");
    }
    let tchars: Vec<char> = text.chars().collect();
    let before: String = tchars[..col].iter().collect();
    let after: String = tchars[col..].iter().collect();
    before.matches(delim).count() % 2 == 1 && after.contains(delim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bullets_numbers_and_tasks() {
        let p = parse_list_prefix("  - hello").unwrap();
        assert_eq!(p.indent, "  ");
        assert_eq!(p.marker, "- ");
        assert_eq!(p.content, "hello");
        assert_eq!(p.next_marker(), "- ");

        let p = parse_list_prefix("9. nine").unwrap();
        assert_eq!(p.next_marker(), "10. ");

        let p = parse_list_prefix("- [x] done").unwrap();
        assert_eq!(p.task, Some(true));
        assert_eq!(p.next_marker(), "- [ ] ");
        assert_eq!(p.content, "done");
    }

    #[test]
    fn non_lists_are_none() {
        assert!(parse_list_prefix("plain text").is_none());
        assert!(parse_list_prefix("-no space").is_none());
        assert!(parse_list_prefix("12 not a list").is_none());
        assert!(parse_list_prefix("").is_none());
    }

    #[test]
    fn empty_item_has_empty_content() {
        let p = parse_list_prefix("- ").unwrap();
        assert!(p.content.is_empty());
    }

    #[test]
    fn heading_levels() {
        assert_eq!(heading_level("# a"), 1);
        assert_eq!(heading_level("### a"), 3);
        assert_eq!(heading_level("#a"), 0);
        assert_eq!(heading_level("text"), 0);
    }

    #[test]
    fn delimiter_context() {
        assert!(inside_delimited("a **bold** b", 6, "**"));
        assert!(!inside_delimited("a **bold** b", 1, "**"));
        assert!(!inside_delimited("a **bold** b", 11, "**"));
        assert!(inside_delimited("x *it* y", 4, "*"));
        assert!(!inside_delimited("**b**", 3, "*"));
    }
}

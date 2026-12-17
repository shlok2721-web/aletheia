//! Block-level parsing: splits a document into lines, classifies each
//! line, and groups lines into [`Block`]s. Delegates to
//! [`crate::inline::parse_inline`] for the text inside headings,
//! paragraphs, and table cells.
//!
//! The parser works on `Vec<&str>` (lines) and a cursor index, which keeps
//! the recursive cases (blockquotes and list items, which both contain
//! arbitrary nested blocks) simple: "parse blocks from this subset of
//! lines" is the same function at every nesting level.

use crate::ast::{Alignment, Block, ListItem, ListKind};
use crate::html_subset::InlineTag;
use crate::inline::parse_inline;

/// Parse a normalized (`\n`-only line endings) document into top-level
/// blocks.
pub fn parse_blocks(source: &str) -> Vec<Block> {
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;
    parse_block_sequence(&lines, &mut i, lines.len(), 0)
}

/// Parse blocks from `lines[*i..end)`, where every line is expected to
/// already have `min_indent` columns of leading whitespace stripped
/// conceptually (we don't mutate `lines`; instead callers pass an
/// `min_indent` and this function skips that many leading spaces/tabs
/// when reading each line, which is how blockquote/list-item nesting
/// shares this same function without copying strings).
fn parse_block_sequence(
    lines: &[&str],
    i: &mut usize,
    end: usize,
    min_indent: usize,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    while *i < end {
        let raw = lines[*i];
        let line = strip_indent(raw, min_indent);

        if line.trim().is_empty() {
            *i += 1;
            continue;
        }

        if let Some(level) = atx_heading_level(line) {
            let text = line.trim_start()[level..]
                .trim()
                .trim_end_matches('#')
                .trim();
            blocks.push(Block::Heading {
                level: level as u8,
                inline: parse_inline(text),
            });
            *i += 1;
            continue;
        }

        if is_thematic_break(line) {
            blocks.push(Block::ThematicBreak);
            *i += 1;
            continue;
        }

        if let Some(fence_char) = fence_open(line) {
            blocks.push(parse_code_block(lines, i, end, min_indent, fence_char));
            continue;
        }

        if is_blockquote_line(line) {
            blocks.push(parse_blockquote(lines, i, end, min_indent));
            continue;
        }

        if let Some(_m) = list_marker(line) {
            blocks.push(parse_list(lines, i, end, min_indent));
            continue;
        }

        if is_table_start(lines, *i, end, min_indent) {
            blocks.push(parse_table(lines, i, end, min_indent));
            continue;
        }

        if is_html_block_start(line) {
            blocks.push(parse_html_block(lines, i, end, min_indent));
            continue;
        }

        blocks.push(parse_paragraph(lines, i, end, min_indent));
    }
    blocks
}

/// Remove up to `n` columns of leading indentation (spaces; a tab counts
/// as advancing to the next multiple of 4). Lines with less indentation
/// than `n` are returned stripped of whatever whitespace they do have —
/// callers only reach that case for genuinely malformed nesting, and
/// failing soft (rather than panicking on an out-of-range slice) keeps the
/// editor usable while the user is mid-edit.
fn strip_indent(line: &str, n: usize) -> &str {
    if n == 0 {
        return line;
    }
    let mut col = 0usize;
    for (byte_idx, ch) in line.char_indices() {
        if col >= n {
            return &line[byte_idx..];
        }
        match ch {
            ' ' => col += 1,
            '\t' => col += 4 - (col % 4),
            _ => return &line[byte_idx..],
        }
    }
    ""
}

fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

fn atx_heading_level(line: &str) -> Option<usize> {
    if leading_spaces(line) > 3 {
        return None;
    }
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) {
        let rest = &trimmed[hashes..];
        if rest.is_empty() || rest.starts_with(' ') {
            return Some(hashes);
        }
    }
    None
}

fn is_thematic_break(line: &str) -> bool {
    let t = line.trim();
    if t.len() < 3 {
        return false;
    }
    for marker in ['-', '*', '_'] {
        let stripped: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        if stripped.len() >= 3 && stripped.chars().all(|c| c == marker) {
            return true;
        }
    }
    false
}

fn fence_open(line: &str) -> Option<char> {
    let t = line.trim_start();
    if leading_spaces(line) > 3 {
        return None;
    }
    for c in ['`', '~'] {
        let run = t.chars().take_while(|ch| *ch == c).count();
        if run >= 3 {
            return Some(c);
        }
    }
    None
}

fn parse_code_block(
    lines: &[&str],
    i: &mut usize,
    end: usize,
    min_indent: usize,
    fence_char: char,
) -> Block {
    let open_line = strip_indent(lines[*i], min_indent);
    let trimmed = open_line.trim_start();
    let fence_len = trimmed.chars().take_while(|c| *c == fence_char).count();
    let lang_raw = trimmed[fence_len..].trim();
    let lang = if lang_raw.is_empty() {
        None
    } else {
        Some(lang_raw.to_string())
    };
    *i += 1;
    let mut code_lines = Vec::new();
    while *i < end {
        let line = strip_indent(lines[*i], min_indent);
        let t = line.trim_start();
        let run = t.chars().take_while(|c| *c == fence_char).count();
        if run >= fence_len && t[run..].trim().is_empty() {
            *i += 1;
            break;
        }
        code_lines.push(line);
        *i += 1;
    }
    Block::CodeBlock {
        lang,
        code: code_lines.join("\n"),
    }
}

fn is_blockquote_line(line: &str) -> bool {
    leading_spaces(line) <= 3 && line.trim_start().starts_with('>')
}

fn parse_blockquote(lines: &[&str], i: &mut usize, end: usize, min_indent: usize) -> Block {
    // Collect the *content* of consecutive blockquote lines (stripping
    // exactly one leading `>` and at most one following space from each),
    // then recursively parse that content as its own block sequence. This
    // means a blockquote containing a nested list, heading, or another
    // blockquote "just works" by recursion rather than special-casing.
    let mut inner_lines: Vec<String> = Vec::new();
    while *i < end {
        let line = strip_indent(lines[*i], min_indent);
        if is_blockquote_line(line) {
            let after_marker = &line.trim_start()[1..];
            let content = after_marker.strip_prefix(' ').unwrap_or(after_marker);
            inner_lines.push(content.to_string());
            *i += 1;
        } else if line.trim().is_empty() {
            // A blank line ends the blockquote in this simplified model
            // (CommonMark technically allows "lazy continuation" across
            // blanks in some cases; we keep the simpler, more predictable
            // rule for an editor where the user sees exactly what they
            // typed).
            break;
        } else {
            break;
        }
    }
    let borrowed: Vec<&str> = inner_lines.iter().map(|s| s.as_str()).collect();
    let mut inner_i = 0;
    let inner_blocks = parse_block_sequence(&borrowed, &mut inner_i, borrowed.len(), 0);
    Block::BlockQuote(inner_blocks)
}

/// Returns `Some((marker_width, ordered, start_number, checked))` where
/// `marker_width` is how many columns the marker + following space(s)
/// occupy (used to compute the child content's indentation level).
struct ListMarker {
    width: usize,
    ordered: bool,
    start: u64,
    checked: Option<bool>,
}

fn list_marker(line: &str) -> Option<ListMarker> {
    if leading_spaces(line) > 3 {
        return None;
    }
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();

    // Unordered: -, *, + followed by a space.
    if let Some(first) = trimmed.chars().next() {
        if matches!(first, '-' | '*' | '+') && trimmed.chars().nth(1) == Some(' ') {
            let (checked, task_width) = parse_task_marker(&trimmed[2..]);
            return Some(ListMarker {
                width: indent + 2 + task_width,
                ordered: false,
                start: 0,
                checked,
            });
        }
    }

    // Ordered: digits followed by `.` or `)` then a space.
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && digits.len() <= 9 {
        let after = &trimmed[digits.len()..];
        if let Some(rest) = after.strip_prefix('.').or_else(|| after.strip_prefix(')')) {
            if rest.starts_with(' ') {
                let start: u64 = digits.parse().unwrap_or(1);
                return Some(ListMarker {
                    width: indent + digits.len() + 2,
                    ordered: true,
                    start,
                    checked: None,
                });
            }
        }
    }
    None
}

/// Given the text right after an unordered list marker + space, detect a
/// task-list checkbox (`[ ] `, `[x] `, `[X] `) and return
/// `(Some(checked), extra_width)` or `(None, 0)`.
fn parse_task_marker(rest: &str) -> (Option<bool>, usize) {
    let mut chars = rest.chars();
    if chars.next() == Some('[') {
        let mark = chars.next();
        if chars.next() == Some(']') && chars.next() == Some(' ') {
            match mark {
                Some(' ') => return (Some(false), 4),
                Some('x') | Some('X') => return (Some(true), 4),
                _ => {}
            }
        }
    }
    (None, 0)
}

fn parse_list(lines: &[&str], i: &mut usize, end: usize, min_indent: usize) -> Block {
    let first_marker = list_marker(strip_indent(lines[*i], min_indent)).expect("caller checked");
    let ordered = first_marker.ordered;
    let mut items = Vec::new();
    let mut saw_blank_between_items = false;

    while *i < end {
        let line = strip_indent(lines[*i], min_indent);
        if line.trim().is_empty() {
            // Look ahead: if the next non-blank line is still part of this
            // list (another item at the same marker type, or indented
            // continuation), remember we saw a blank (makes the list
            // "loose") and keep going; otherwise stop.
            let mut j = *i;
            while j < end && strip_indent(lines[j], min_indent).trim().is_empty() {
                j += 1;
            }
            if j >= end {
                *i = j;
                break;
            }
            let next_line = strip_indent(lines[j], min_indent);
            let still_in_list =
                list_marker(next_line).is_some() || leading_spaces(next_line) >= first_marker.width;
            if !still_in_list {
                *i = j;
                break;
            }
            saw_blank_between_items = true;
            *i = j;
            continue;
        }

        let Some(marker) = list_marker(line) else {
            // A plain-indented continuation line of the previous item?
            if leading_spaces(line) >= first_marker.width {
                if let Some(last) = items.last_mut() {
                    append_continuation_line(last, line, first_marker.width);
                    *i += 1;
                    continue;
                }
            }
            break;
        };
        if marker.ordered != ordered {
            break; // switching list type ends this list
        }

        // Gather this item's own lines: the marker line itself, plus any
        // subsequent lines indented at least `marker.width` (continuation
        // / nested blocks), stopping at the next sibling marker or a
        // clearly-dedented line.
        let mut item_lines: Vec<String> = Vec::new();
        // NOTE: `strip_indent` only removes *whitespace*, so it can never
        // remove the marker itself (`- `, `1. `, `- [ ] `). Slice past the
        // marker by byte width instead (markers are pure ASCII, so
        // `marker.width` is always a char boundary; `get` keeps it
        // panic-free regardless). Using `strip_indent` here made the item
        // content `- foo` again, so parsing the item re-entered
        // `parse_list` on identical input forever -> stack overflow.
        let first_content = line.get(marker.width..).unwrap_or("");
        item_lines.push(first_content.to_string());
        *i += 1;
        while *i < end {
            let candidate = strip_indent(lines[*i], min_indent);
            if candidate.trim().is_empty() {
                // A blank line might just separate paragraphs *within*
                // this item; peek further to decide.
                let mut j = *i;
                while j < end && strip_indent(lines[j], min_indent).trim().is_empty() {
                    j += 1;
                }
                if j < end {
                    let after_blank = strip_indent(lines[j], min_indent);
                    if leading_spaces(after_blank) >= marker.width {
                        for _ in *i..j {
                            item_lines.push(String::new());
                        }
                        *i = j;
                        continue;
                    }
                }
                break;
            }
            if leading_spaces(candidate) >= marker.width {
                item_lines.push(strip_indent(candidate, marker.width).to_string());
                *i += 1;
            } else {
                break;
            }
        }
        let borrowed: Vec<&str> = item_lines.iter().map(|s| s.as_str()).collect();
        let mut inner_i = 0;
        let blocks = parse_block_sequence(&borrowed, &mut inner_i, borrowed.len(), 0);
        items.push(ListItem {
            blocks,
            checked: marker.checked,
        });
    }

    Block::List {
        kind: if ordered {
            ListKind::Ordered {
                start: first_marker.start,
            }
        } else {
            ListKind::Unordered
        },
        tight: !saw_blank_between_items,
        items,
    }
}

fn append_continuation_line(item: &mut ListItem, line: &str, width: usize) {
    let content = strip_indent(line, width);
    if let Some(Block::Paragraph(_)) = item.blocks.last() {
        // Re-parse the whole paragraph's accumulated text; simplest
        // correct approach given paragraphs store already-parsed inlines
        // rather than raw text. This path (lazy continuation lines after
        // list-item re-entry) is rare enough in practice that the small
        // re-parse cost is irrelevant to overall editor latency.
        if let Some(Block::Paragraph(inlines)) = item.blocks.pop() {
            let mut combined = inlines_to_plain_source(&inlines);
            combined.push(' ');
            combined.push_str(content.trim());
            item.blocks.push(Block::Paragraph(parse_inline(&combined)));
        }
    } else {
        item.blocks
            .push(Block::Paragraph(parse_inline(content.trim())));
    }
}

/// Best-effort reconstruction of plain text from already-parsed inlines,
/// used only by the rare lazy-continuation-line path above.
fn inlines_to_plain_source(inlines: &[crate::ast::Inline]) -> String {
    use crate::ast::Inline::*;
    let mut s = String::new();
    for i in inlines {
        match i {
            Text(t) => s.push_str(t),
            Bold(v) | Italic(v) | Underline(v) | Strikethrough(v) | Highlight(v)
            | Superscript(v) | Subscript(v) => s.push_str(&inlines_to_plain_source(v)),
            Code(c) => s.push_str(c),
            Link { text, .. } => s.push_str(&inlines_to_plain_source(text)),
            Image { alt, .. } => s.push_str(alt),
            LineBreak => s.push(' '),
        }
    }
    s
}

fn is_table_start(lines: &[&str], i: usize, end: usize, min_indent: usize) -> bool {
    if i + 1 >= end {
        return false;
    }
    let header = strip_indent(lines[i], min_indent);
    let delim = strip_indent(lines[i + 1], min_indent);
    header.contains('|') && is_table_delimiter_row(delim)
}

fn is_table_delimiter_row(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return false;
    }
    t.split('|').all(|cell| {
        let c = cell.trim();
        !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':'))
    })
}

fn split_table_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    // Split on unescaped pipes.
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            cur.push('|');
            chars.next();
        } else if c == '|' {
            cells.push(cur.trim().to_string());
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn parse_table(lines: &[&str], i: &mut usize, end: usize, min_indent: usize) -> Block {
    let header_cells = split_table_row(strip_indent(lines[*i], min_indent));
    let delim_cells = split_table_row(strip_indent(lines[*i + 1], min_indent));
    let alignment: Vec<Alignment> = delim_cells
        .iter()
        .map(|c| {
            let left = c.starts_with(':');
            let right = c.ends_with(':');
            match (left, right) {
                (true, true) => Alignment::Center,
                (true, false) => Alignment::Left,
                (false, true) => Alignment::Right,
                (false, false) => Alignment::None,
            }
        })
        .collect();
    *i += 2;
    let mut rows = Vec::new();
    while *i < end {
        let line = strip_indent(lines[*i], min_indent);
        if line.trim().is_empty() || !line.contains('|') {
            break;
        }
        let cells = split_table_row(line);
        rows.push(cells.iter().map(|c| parse_inline(c)).collect());
        *i += 1;
    }
    Block::Table {
        alignment,
        header: header_cells.iter().map(|c| parse_inline(c)).collect(),
        rows,
    }
}

fn is_html_block_start(line: &str) -> bool {
    let t = line.trim_start();
    if !t.starts_with('<') {
        return false;
    }
    // Only recognise it as a dedicated HTML *block* if the whole line is
    // just that one whitelisted container/void tag (nothing else on the
    // line) — e.g. a lone `<hr>` or a `<mark>` wrapping the entire line.
    // Anything more complex is handled perfectly well as inline HTML
    // inside a normal paragraph by `inline::parse_inline`.
    let name_end = t[1..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '/'))
        .map(|p| p + 1)
        .unwrap_or(t.len());
    let name = t[1..name_end].trim_start_matches('/');
    InlineTag::from_name(name).is_some() || crate::html_subset::BlockTag::from_name(name).is_some()
}

fn parse_html_block(lines: &[&str], i: &mut usize, end: usize, min_indent: usize) -> Block {
    let mut raw_lines = Vec::new();
    while *i < end {
        let line = strip_indent(lines[*i], min_indent);
        if line.trim().is_empty() {
            *i += 1;
            break;
        }
        raw_lines.push(line.to_string());
        *i += 1;
    }
    Block::HtmlBlock(raw_lines.join("\n"))
}

fn parse_paragraph(lines: &[&str], i: &mut usize, end: usize, min_indent: usize) -> Block {
    let mut joined = String::new();
    while *i < end {
        let line = strip_indent(lines[*i], min_indent);
        if line.trim().is_empty() {
            *i += 1;
            break;
        }
        // Stop if the next line starts a different block type, so e.g. a
        // heading right after a paragraph (no blank line between, which is
        // technically lazy-continuation territory in full CommonMark) is
        // still recognised as its own block — much more predictable for a
        // live-typing editor.
        if atx_heading_level(line).is_some()
            || is_thematic_break(line)
            || fence_open(line).is_some()
            || is_blockquote_line(line)
            || list_marker(line).is_some()
        {
            break;
        }
        if !joined.is_empty() {
            joined.push('\n');
        }
        joined.push_str(line);
        *i += 1;
    }
    Block::Paragraph(parse_inline(joined.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Inline;

    #[test]
    fn thematic_break_variants() {
        for s in ["---", "***", "___", "- - -", "* * * *"] {
            assert_eq!(
                parse_blocks(s),
                vec![Block::ThematicBreak],
                "failed for {s:?}"
            );
        }
    }

    #[test]
    fn fenced_code_block_with_language() {
        let blocks = parse_blocks("```rust\nfn main() {}\n```");
        assert_eq!(
            blocks,
            vec![Block::CodeBlock {
                lang: Some("rust".into()),
                code: "fn main() {}".into(),
            }]
        );
    }

    #[test]
    fn simple_unordered_list() {
        let blocks = parse_blocks("- one\n- two\n- three");
        let Block::List { kind, items, tight } = &blocks[0] else {
            panic!("expected list")
        };
        assert_eq!(*kind, ListKind::Unordered);
        assert!(tight);
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn ordered_list_with_custom_start() {
        let blocks = parse_blocks("5. five\n6. six");
        let Block::List { kind, .. } = &blocks[0] else {
            panic!("expected list")
        };
        assert_eq!(*kind, ListKind::Ordered { start: 5 });
    }

    #[test]
    fn task_list_checked_state() {
        let blocks = parse_blocks("- [ ] todo\n- [x] done");
        let Block::List { items, .. } = &blocks[0] else {
            panic!("expected list")
        };
        assert_eq!(items[0].checked, Some(false));
        assert_eq!(items[1].checked, Some(true));
    }

    #[test]
    fn blockquote_with_nested_paragraph() {
        let blocks = parse_blocks(
            "> Statement (I) : Something true.\n>\n> Statement (II) : Something else.",
        );
        let Block::BlockQuote(inner) = &blocks[0] else {
            panic!("expected blockquote")
        };
        assert_eq!(inner.len(), 2);
    }

    #[test]
    fn blockquote_with_option_lines_like_the_reference_note_format() {
        let src = "> \\(a\\) Option A\n>\n> \\(b\\) Option B";
        let blocks = parse_blocks(src);
        let Block::BlockQuote(inner) = &blocks[0] else {
            panic!("expected blockquote")
        };
        assert_eq!(inner.len(), 2);
        let Block::Paragraph(inlines) = &inner[0] else {
            panic!("expected paragraph")
        };
        assert_eq!(inlines, &vec![Inline::Text("(a) Option A".into())]);
    }

    #[test]
    fn pipe_table() {
        let src = "| A | B |\n|---|---:|\n| 1 | 2 |";
        let blocks = parse_blocks(src);
        let Block::Table {
            alignment,
            header,
            rows,
        } = &blocks[0]
        else {
            panic!("expected table")
        };
        assert_eq!(alignment, &vec![Alignment::None, Alignment::Right]);
        assert_eq!(header.len(), 2);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn paragraph_breaks_before_a_following_heading_with_no_blank_line() {
        let blocks = parse_blocks("para text\n# Heading");
        assert_eq!(blocks.len(), 2);
        assert!(matches!(blocks[1], Block::Heading { level: 1, .. }));
    }

    #[test]
    fn list_item_content_excludes_the_marker() {
        // Regression: the marker used to stay in the item text, so parsing
        // never terminated (stack overflow).
        let blocks = parse_blocks("- one");
        let Block::List { items, .. } = &blocks[0] else {
            panic!("expected list")
        };
        assert_eq!(
            items[0].blocks,
            vec![Block::Paragraph(vec![crate::ast::Inline::Text(
                "one".into()
            )])]
        );
    }

    #[test]
    fn empty_and_task_and_nested_items_terminate() {
        for src in [
            "- ",
            "1. ",
            "- [ ] ",
            "- [x] done",
            "- a\n  - b\n    - c",
            "1. a\n   1. b",
            "- - - x",
            "> - quote item",
        ] {
            let _ = parse_blocks(src);
        }
    }
}

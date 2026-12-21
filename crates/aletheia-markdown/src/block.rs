//! Block-level parsing: splits a document into lines, classifies each
//! line, and groups lines into [`Block`]s. Delegates to
//! [`crate::inline::parse_inline`] for the text inside headings,
//! paragraphs, and table cells.
//!
//! The parser works on `Vec<&str>` (lines) and a cursor index, which keeps
//! the recursive cases (blockquotes and list items, which both contain
//! arbitrary nested blocks) simple: "parse blocks from this subset of
//! lines" is the same function at every nesting level.

use crate::ast::{Alignment, Block, Inline, ListItem, ListKind};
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

        // A block of plain text that merely *looks* like a table — columns
        // lined up with runs of spaces/tabs, no pipes, maybe a stray
        // misaligned cell here and there — renders as a real table too, not
        // just as a wrapped paragraph. Requires at least 3 columns (2 is too
        // easily just a wrapped two-word line) and is tolerant of minor
        // formatting issues (see `table_edit::convert_aligned_min_cols`).
        if let Some(table_end) = space_table_span(lines, *i, end, min_indent, SPACE_TABLE_MIN_COLS)
        {
            let span: Vec<&str> = (*i..table_end)
                .map(|k| strip_indent(lines[k], min_indent))
                .collect();
            if let Some(block) = parse_space_table(&span, SPACE_TABLE_MIN_COLS) {
                blocks.push(block);
                *i = table_end;
                continue;
            }
        }

        if is_html_block_start(line) {
            blocks.extend(parse_html_block(lines, i, end, min_indent));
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
    let cells = split_table_row(line);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            !cell.is_empty() && cell.contains('-') && cell.chars().all(|ch| matches!(ch, '-' | ':'))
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

/// Columns required in the first line before we even consider a
/// pipe-free run of lines as an implicit ("space-aligned") table.
const SPACE_TABLE_MIN_COLS: usize = 3;

/// The exclusive end of a run of lines starting at `i` that *might* be a
/// loosely space-aligned table: the candidate line itself must already
/// split into at least `min_cols` columns on runs of 2+ spaces/tabs, and
/// isn't some other block's opener. The run then extends, like a
/// paragraph, over subsequent non-blank lines that aren't another block's
/// start and don't contain `|` — except a line made purely of `-`/`=`/`_`
/// (a hand-typed header/body divider), which is allowed through without
/// ending the run. Whether the collected lines actually convert to a
/// table (consistent column counts, etc.) is decided afterwards by
/// `table_edit::convert_aligned_min_cols`; this only bounds the candidate
/// span so a failed conversion costs nothing (the normal paragraph /
/// thematic-break logic takes back over, untouched).
fn space_table_span(
    lines: &[&str],
    i: usize,
    end: usize,
    min_indent: usize,
    min_cols: usize,
) -> Option<usize> {
    let first = strip_indent(lines[i], min_indent);
    if first.contains('|') || crate::table_edit::split_aligned(first).len() < min_cols {
        return None;
    }
    if atx_heading_level(first).is_some()
        || is_thematic_break(first)
        || fence_open(first).is_some()
        || is_blockquote_line(first)
        || list_marker(first).is_some()
        || is_html_block_start(first)
    {
        return None;
    }
    let mut j = i + 1;
    while j < end {
        let line = strip_indent(lines[j], min_indent);
        if line.trim().is_empty() {
            break;
        }
        if crate::table_edit::is_rule(line) {
            j += 1;
            continue;
        }
        if line.contains('|')
            || atx_heading_level(line).is_some()
            || is_blockquote_line(line)
            || list_marker(line).is_some()
            || fence_open(line).is_some()
            || is_html_block_start(line)
        {
            break;
        }
        j += 1;
    }
    Some(j)
}

/// Convert an already-bounded candidate span (see [`space_table_span`])
/// into a real table block, by first turning it into pipe-table Markdown
/// (reusing `table_edit`'s fuzzy column matching) and then parsing that
/// with the normal pipe-table parser.
fn parse_space_table(lines: &[&str], min_cols: usize) -> Option<Block> {
    let md = crate::table_edit::convert_aligned_min_cols(lines, min_cols)?;
    let table_lines: Vec<&str> = md.split('\n').collect();
    let mut k = 0;
    Some(parse_table(&table_lines, &mut k, table_lines.len(), 0))
}

fn is_html_block_start(line: &str) -> bool {
    let t = line.trim_start();
    if !t.starts_with('<') || t.starts_with("<!--") {
        return false;
    }
    let Some((name, closing, _, _)) = html_tag_token(t, 0) else {
        return false;
    };
    !closing && is_supported_html_block(&name)
}

fn is_supported_html_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "section"
            | "article"
            | "main"
            | "nav"
            | "header"
            | "footer"
            | "aside"
            | "figure"
            | "figcaption"
            | "details"
            | "summary"
            | "address"
            | "caption"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "ul"
            | "ol"
            | "dl"
            | "dt"
            | "dd"
            | "pre"
            | "table"
            | "hr"
    )
}

fn parse_html_block(lines: &[&str], i: &mut usize, end: usize, min_indent: usize) -> Vec<Block> {
    let first = strip_indent(lines[*i], min_indent).trim_start();
    let Some((name, _, open_end, self_closing)) = html_tag_token(first, 0) else {
        return vec![Block::Paragraph(parse_inline(first))];
    };
    let is_void = name == "hr" || self_closing;
    let mut raw_lines = Vec::new();

    while *i < end {
        let line = strip_indent(lines[*i], min_indent);
        if line.trim().is_empty() {
            // Blank lines are valid inside a multi-line HTML element. Keep
            // them only when a matching close tag exists later; otherwise
            // treat this as an unfinished tag and let Markdown resume.
            let close = format!("</{name}");
            let has_close_ahead = lines[*i + 1..end]
                .iter()
                .any(|candidate| candidate.to_ascii_lowercase().contains(&close));
            if !has_close_ahead {
                break;
            }
            raw_lines.push(String::new());
            *i += 1;
            continue;
        }

        raw_lines.push(if raw_lines.is_empty() {
            line.trim_start().to_string()
        } else {
            line.to_string()
        });
        *i += 1;
        if is_void {
            break;
        }

        let raw = raw_lines.join("\n");
        if html_element_inner(&raw, 0, open_end, &name).is_some() {
            break;
        }
    }

    parse_html_fragment(&raw_lines.join("\n"))
}

/// Convert the safe block-level HTML subset to the same AST used by
/// Markdown. No HTML is executed and unsupported tags remain literal text.
fn parse_html_fragment(source: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    while cursor < source.len() {
        while cursor < source.len() {
            let Some(ch) = source[cursor..].chars().next() else {
                break;
            };
            if !ch.is_whitespace() {
                break;
            }
            cursor += ch.len_utf8();
        }
        if cursor >= source.len() {
            break;
        }

        let Some(open) = source[cursor..].find('<').map(|n| cursor + n) else {
            let tail = source[cursor..].trim();
            if !tail.is_empty() {
                blocks.extend(parse_html_blocks(tail));
            }
            break;
        };
        if open > cursor {
            let text = source[cursor..open].trim();
            if !text.is_empty() {
                blocks.extend(parse_html_blocks(text));
            }
        }

        let Some((name, closing, open_end, self_closing)) = html_tag_token(source, open) else {
            let next = source[open..].chars().next().unwrap().len_utf8();
            blocks.extend(parse_blocks(&source[open..open + next]));
            cursor = open + next;
            continue;
        };
        if closing {
            // Orphan closing tags are visible text, never silently eaten.
            let end = open_end;
            blocks.push(Block::Paragraph(parse_inline(&source[open..end])));
            cursor = end;
            continue;
        }

        let is_block = is_supported_html_block(&name);
        if !is_block {
            // Keep inline markup together with its surrounding paragraph.
            let end = source[open..]
                .find('\n')
                .map(|n| open + n)
                .unwrap_or(source.len());
            let part = source[open..end].trim();
            if !part.is_empty() {
                blocks.extend(parse_html_blocks(part));
            }
            cursor = end;
            continue;
        }

        let attrs = html_attributes(&source[open..open_end]);
        if name == "hr" {
            blocks.push(Block::ThematicBreak);
            cursor = open_end;
            continue;
        }
        if self_closing {
            cursor = open_end;
            continue;
        }
        let Some((inner, after)) = html_element_inner(source, open, open_end, &name) else {
            // Incomplete HTML while typing: preserve it as plain text.
            let end = source[open..]
                .find('\n')
                .map(|n| open + n)
                .unwrap_or(source.len());
            blocks.extend(parse_html_blocks(source[open..end].trim()));
            cursor = end;
            continue;
        };

        match name.as_str() {
            "p" => {
                blocks.push(Block::Paragraph(parse_html_inline(inner.trim())));
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = name[1..].parse::<u8>().unwrap_or(1);
                blocks.push(Block::Heading {
                    level,
                    inline: parse_html_inline(inner.trim()),
                });
            }
            "blockquote" => blocks.push(Block::BlockQuote(parse_html_fragment(inner))),
            "div" | "section" | "article" | "main" | "nav" | "header" | "footer" | "aside"
            | "figure" | "details" | "dl" => {
                blocks.extend(parse_html_fragment(inner));
            }
            "figcaption" | "address" | "dd" | "caption" => {
                blocks.push(Block::Paragraph(parse_html_inline(inner.trim())));
            }
            "summary" | "dt" => {
                blocks.push(Block::Heading {
                    level: 4,
                    inline: parse_html_inline(inner.trim()),
                });
            }
            "ul" | "ol" => {
                let mut items = Vec::new();
                for (li_inner, _) in html_elements_named(inner, "li") {
                    let item_blocks = parse_html_fragment(li_inner);
                    items.push(ListItem {
                        blocks: if item_blocks.is_empty() {
                            vec![Block::Paragraph(Vec::new())]
                        } else {
                            item_blocks
                        },
                        checked: None,
                    });
                }
                if !items.is_empty() {
                    let kind = if name == "ol" {
                        ListKind::Ordered {
                            start: attrs.get("start").and_then(|v| v.parse().ok()).unwrap_or(1),
                        }
                    } else {
                        ListKind::Unordered
                    };
                    blocks.push(Block::List {
                        kind,
                        tight: true,
                        items,
                    });
                }
            }
            "pre" => {
                let code_element = html_elements_named(inner, "code").into_iter().next();
                let code = code_element
                    .map(|(code_inner, _)| html_unescape(code_inner))
                    .unwrap_or_else(|| html_unescape(inner));
                let code_class = code_element
                    .and_then(|(_, tag)| html_attributes(tag).remove("class"))
                    .or_else(|| attrs.get("class").cloned());
                let lang = code_class.as_deref().and_then(|value| {
                    value
                        .split_whitespace()
                        .find_map(|part| part.strip_prefix("language-").map(str::to_string))
                });
                blocks.push(Block::CodeBlock {
                    lang,
                    code: code.trim_matches('\n').to_string(),
                });
            }
            "table" => {
                if let Some(table) = parse_html_table(inner) {
                    if let Some((caption, _)) =
                        html_elements_named(inner, "caption").into_iter().next()
                    {
                        blocks.push(Block::Paragraph(parse_html_inline(caption.trim())));
                    }
                    blocks.push(table);
                } else {
                    blocks.push(Block::Paragraph(parse_inline(&source[open..after])));
                }
            }
            _ => blocks.push(Block::Paragraph(parse_inline(source[open..after].trim()))),
        }
        cursor = after;
    }
    blocks
}

/// Return `(lowercase tag name, is closing, byte after >, self-closing)`.
fn html_tag_token(source: &str, start: usize) -> Option<(String, bool, usize, bool)> {
    let bytes = source.as_bytes();
    if bytes.get(start) != Some(&b'<') {
        return None;
    }
    let mut i = start + 1;
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let name_start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    let name = source[name_start..i].to_ascii_lowercase();
    let mut quote = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'\'' | b'"' => quote = Some(b),
                b'>' => {
                    let self_closing = source[start..i].trim_end().ends_with('/');
                    return Some((name, closing, i + 1, self_closing));
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn html_element_inner<'a>(
    source: &'a str,
    open: usize,
    open_end: usize,
    name: &str,
) -> Option<(&'a str, usize)> {
    let mut depth = 1usize;
    let mut cursor = open_end;
    while cursor < source.len() {
        let offset = source[cursor..].find('<')?;
        let at = cursor + offset;
        let Some((tag, closing, tag_end, self_closing)) = html_tag_token(source, at) else {
            cursor = at + 1;
            continue;
        };
        if tag == name {
            if closing {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((&source[open_end..at], tag_end));
                }
            } else if !self_closing {
                depth += 1;
            }
        }
        cursor = tag_end;
    }
    let _ = open;
    None
}

fn html_elements_named<'a>(source: &'a str, wanted: &str) -> Vec<(&'a str, &'a str)> {
    let mut result = Vec::new();
    let mut cursor = 0usize;
    while cursor < source.len() {
        let Some(offset) = source[cursor..].find('<') else {
            break;
        };
        let open = cursor + offset;
        let Some((name, closing, open_end, self_closing)) = html_tag_token(source, open) else {
            cursor = open + 1;
            continue;
        };
        if name == wanted && !closing && !self_closing {
            if let Some((inner, after)) = html_element_inner(source, open, open_end, wanted) {
                result.push((inner, &source[open..open_end]));
                cursor = after;
                continue;
            }
        }
        cursor = open_end;
    }
    result
}

fn html_attributes(tag: &str) -> std::collections::HashMap<String, String> {
    let mut attrs = std::collections::HashMap::new();
    let Some(end) = tag.find('>') else {
        return attrs;
    };
    let mut i = tag[1..]
        .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .map(|n| n + 1)
        .unwrap_or(end);
    while i < end {
        while i < end && (tag.as_bytes()[i].is_ascii_whitespace() || tag.as_bytes()[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < end
            && (tag.as_bytes()[i].is_ascii_alphanumeric()
                || matches!(tag.as_bytes()[i], b'-' | b'_' | b':'))
        {
            i += 1;
        }
        if start == i {
            i += 1;
            continue;
        }
        let name = tag[start..i].to_ascii_lowercase();
        while i < end && tag.as_bytes()[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end || tag.as_bytes()[i] != b'=' {
            // Boolean attributes (e.g. `hidden`) have no value.
            continue;
        }
        i += 1;
        while i < end && tag.as_bytes()[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            break;
        }
        let value = if tag.as_bytes()[i] == b'\'' || tag.as_bytes()[i] == b'"' {
            let q = tag.as_bytes()[i];
            i += 1;
            let value_start = i;
            while i < end && tag.as_bytes()[i] != q {
                i += 1;
            }
            let value = tag[value_start..i].to_string();
            if i < end {
                i += 1;
            }
            value
        } else {
            let value_start = i;
            while i < end && !tag.as_bytes()[i].is_ascii_whitespace() {
                i += 1;
            }
            tag[value_start..i].to_string()
        };
        attrs.entry(name).or_insert(value);
    }
    attrs
}

fn parse_html_table(source: &str) -> Option<Block> {
    let rows = html_elements_named(source, "tr");
    if rows.is_empty() {
        return None;
    }
    let mut all_rows: Vec<Vec<Vec<Inline>>> = Vec::new();
    for (row_inner, _) in rows {
        let cells = html_table_cells(row_inner)
            .into_iter()
            .map(|(cell_inner, _)| parse_html_inline(cell_inner.trim()))
            .collect::<Vec<_>>();
        if !cells.is_empty() {
            all_rows.push(cells);
        }
    }
    if all_rows.is_empty() {
        return None;
    }
    let header = all_rows.remove(0);
    // The first row becomes the semantic header. HTML tables using <td>
    // for their first row remain readable as well as conventional <th> rows.
    Some(Block::Table {
        alignment: vec![Alignment::None; header.len()],
        header,
        rows: all_rows,
    })
}

/// Extract HTML table cells in source order, supporting rows that mix
/// `<th>` and `<td>` cells instead of collecting each tag kind separately.
fn html_table_cells(source: &str) -> Vec<(&str, &'static str)> {
    let mut result = Vec::new();
    let mut cursor = 0usize;
    while cursor < source.len() {
        let Some(offset) = source[cursor..].find('<') else {
            break;
        };
        let open = cursor + offset;
        let Some((name, closing, open_end, self_closing)) = html_tag_token(source, open) else {
            cursor = open + 1;
            continue;
        };
        if !closing && !self_closing && (name == "th" || name == "td") {
            if let Some((inner, after)) = html_element_inner(source, open, open_end, &name) {
                result.push((inner, if name == "th" { "th" } else { "td" }));
                cursor = after;
                continue;
            }
        }
        cursor = open_end;
    }
    result
}

/// Parse Markdown-like text inside an HTML wrapper, then decode HTML
/// character references in the resulting text nodes. Decoding after parsing
/// keeps escaped markup such as `&lt;strong&gt;` as literal visible text.
fn parse_html_blocks(source: &str) -> Vec<Block> {
    let mut blocks = parse_blocks(source);
    decode_html_entities_blocks(&mut blocks);
    blocks
}

fn decode_html_entities_blocks(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Heading { inline, .. } | Block::Paragraph(inline) => {
                decode_html_entities_inlines(inline);
            }
            Block::BlockQuote(inner) => decode_html_entities_blocks(inner),
            Block::List { items, .. } => {
                for item in items {
                    decode_html_entities_blocks(&mut item.blocks);
                }
            }
            Block::Table { header, rows, .. } => {
                for cell in header {
                    decode_html_entities_inlines(cell);
                }
                for row in rows {
                    for cell in row {
                        decode_html_entities_inlines(cell);
                    }
                }
            }
            Block::CodeBlock { .. } | Block::ThematicBreak | Block::HtmlBlock(_) => {}
        }
    }
}

/// Parse inline markup in an HTML element, then decode entities only in
/// text/attribute values. Decoding after tokenization prevents an escaped
/// `&lt;strong&gt;` from becoming active markup.
fn parse_html_inline(source: &str) -> Vec<Inline> {
    let mut inlines = parse_inline(source);
    decode_html_entities_inlines(&mut inlines);
    inlines
}

fn decode_html_entities_inlines(inlines: &mut [Inline]) {
    for inline in inlines {
        match inline {
            Inline::Text(value) => *value = html_unescape(value),
            Inline::Bold(inner)
            | Inline::Italic(inner)
            | Inline::Underline(inner)
            | Inline::Strikethrough(inner)
            | Inline::Highlight(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner) => decode_html_entities_inlines(inner),
            Inline::Link { text, href, title } => {
                decode_html_entities_inlines(text);
                *href = html_unescape(href);
                if let Some(value) = title {
                    *value = html_unescape(value);
                }
            }
            Inline::Image {
                alt, src, title, ..
            } => {
                *alt = html_unescape(alt);
                *src = html_unescape(src);
                if let Some(value) = title {
                    *value = html_unescape(value);
                }
            }
            Inline::Code(value) => *value = html_unescape(value),
            Inline::LineBreak => {}
        }
    }
}

/// Decode the common named entities plus decimal/hex numeric entities.
/// Unknown or malformed references are left untouched.
fn html_unescape(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0usize;
    while cursor < source.len() {
        let Some(offset) = source[cursor..].find('&') else {
            output.push_str(&source[cursor..]);
            break;
        };
        let amp = cursor + offset;
        output.push_str(&source[cursor..amp]);
        let Some(semi_rel) = source[amp..].find(';') else {
            output.push_str(&source[amp..]);
            break;
        };
        let semi = amp + semi_rel;
        if semi - amp > 16 {
            output.push('&');
            cursor = amp + 1;
            continue;
        }
        let entity = &source[amp + 1..semi];
        let decoded = if let Some(number) = entity
            .strip_prefix("#x")
            .or_else(|| entity.strip_prefix("#X"))
        {
            u32::from_str_radix(number, 16)
                .ok()
                .and_then(char::from_u32)
        } else if let Some(number) = entity.strip_prefix('#') {
            number.parse::<u32>().ok().and_then(char::from_u32)
        } else {
            match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('\"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{00a0}'),
                "copy" => Some('©'),
                "reg" => Some('®'),
                "trade" => Some('™'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "hellip" => Some('…'),
                "lsquo" => Some('‘'),
                "rsquo" => Some('’'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                "bull" => Some('•'),
                "middot" => Some('·'),
                "times" => Some('×'),
                "divide" => Some('÷'),
                "euro" => Some('€'),
                "pound" => Some('£'),
                "yen" => Some('¥'),
                "cent" => Some('¢'),
                _ => None,
            }
        };
        if let Some(ch) = decoded {
            output.push(ch);
            cursor = semi + 1;
        } else {
            output.push('&');
            cursor = amp + 1;
        }
    }
    output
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
            || is_table_start(lines, *i, end, min_indent)
            || is_html_block_start(line)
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
    fn pipe_table_without_outer_pipes_is_supported_too() {
        let blocks = parse_blocks("Name | Value\n:--- | ---:\nAda | 42");
        let Block::Table {
            header,
            rows,
            alignment,
        } = &blocks[0]
        else {
            panic!("expected table");
        };
        assert_eq!(header.len(), 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(alignment, &vec![Alignment::Left, Alignment::Right]);
    }

    #[test]
    fn table_after_paragraph_without_blank_line_is_still_detected() {
        let blocks = parse_blocks("Intro\n| A | B |\n|---|---|\n| 1 | 2 |");
        assert!(matches!(blocks.first(), Some(Block::Paragraph(_))));
        assert!(matches!(blocks.get(1), Some(Block::Table { .. })));
    }

    #[test]
    fn html_table_with_thead_tbody_and_blank_lines_renders_as_table_ast() {
        let source = "<table>\n<thead>\n<tr><th>Name</th><th>Role</th></tr>\n</thead>\n\n<tbody>\n<tr><td>Ada</td><td>Engineer</td></tr>\n</tbody>\n</table>";
        let blocks = parse_blocks(source);
        let Block::Table { header, rows, .. } = &blocks[0] else {
            panic!("expected HTML table to become a table block: {blocks:?}");
        };
        assert_eq!(header.len(), 2);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn html_table_preserves_mixed_header_and_data_cell_order() {
        let blocks = parse_blocks(
            "<table><tr><th>A</th><td>B</td></tr><tr><td>1</td><td>2</td></tr></table>",
        );
        let Block::Table { header, rows, .. } = &blocks[0] else {
            panic!("expected HTML table");
        };
        assert_eq!(header.len(), 2);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn html_entities_decode_without_activating_escaped_markup() {
        let blocks = parse_blocks("<p>A &amp; B &#8212; &lt;strong&gt;literal&lt;/strong&gt;</p>");
        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("expected HTML paragraph");
        };
        assert_eq!(
            inlines,
            &vec![Inline::Text("A & B — <strong>literal</strong>".into())],
        );
    }

    #[test]
    fn html_blocks_render_common_semantic_elements() {
        let blocks = parse_blocks("<main>\n<h2>Heading</h2>\n<p>Text with <strong>bold</strong>.</p>\n<ul><li>First</li><li>Second</li></ul>\n</main>");
        assert!(matches!(
            blocks.first(),
            Some(Block::Heading { level: 2, .. })
        ));
        assert!(blocks
            .iter()
            .any(|block| matches!(block, Block::Paragraph(_))));
        assert!(blocks
            .iter()
            .any(|block| matches!(block, Block::List { .. })));
    }

    #[test]
    fn html_wrapper_decodes_entities_in_plain_text_content() {
        let blocks = parse_blocks("<div>Tom &amp; Ada</div>");
        assert_eq!(
            blocks,
            vec![Block::Paragraph(vec![Inline::Text("Tom & Ada".into())])],
        );
    }

    #[test]
    fn unsafe_html_blocks_remain_visible_not_interpreted() {
        let blocks = parse_blocks("<script>alert(1)</script>");
        assert!(matches!(blocks.as_slice(), [Block::Paragraph(_)]));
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

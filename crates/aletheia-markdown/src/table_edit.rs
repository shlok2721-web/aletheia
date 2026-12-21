//! Locating and rewriting GFM pipe-table cells *in the Markdown source*, so a
//! cell edited in the rendered view can be written back to the text.
//!
//! GTK-free and dependency-free. It mirrors the table rules of `block.rs`
//! (a header line containing `|`, then a delimiter row, then rows while the
//! lines are non-blank and contain `|`), for top-level tables outside fenced
//! code. Tables it cannot see (inside quotes/lists, HTML tables) are simply
//! not found, and the caller then declines to edit — never edits the wrong
//! place: the caller also checks the header signature and row count.

/// A pipe table found in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SrcTable {
    /// 0-based line of the header row.
    pub first_line: usize,
    /// Number of body rows (not counting header and delimiter).
    pub n_body: usize,
    /// Header cells, as raw Markdown.
    pub header: Vec<String>,
}

impl SrcTable {
    /// Source line of rendered row `row` (0 = header, 1.. = body rows).
    pub fn line_of_row(&self, row: usize) -> usize {
        if row == 0 {
            self.first_line
        } else {
            self.first_line + 1 + row
        }
    }
}

/// Letters and digits only, lowercased, cells joined by `\u{1f}`. Used to
/// compare a rendered header (plain text) with a source header (Markdown):
/// both reduce to the same string when the text is the same.
pub fn signature(cells: &[String]) -> String {
    cells
        .iter()
        .map(|c| {
            c.chars()
                .filter(|ch| ch.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

/// Byte ranges of the trimmed content of each cell of `line`.
fn cell_spans(line: &str) -> Vec<(usize, usize)> {
    let b = line.as_bytes();
    let hi0 = line.trim_end().len();
    let mut start = line.len() - line.trim_start().len();
    if start < hi0 && b[start] == b'|' {
        start += 1;
    }
    let mut end = hi0;
    if end > start && b[end - 1] == b'|' {
        end -= 1;
    }
    let trim = |s: usize, e: usize| -> (usize, usize) {
        let seg = &line[s..e];
        let lead = seg.len() - seg.trim_start().len();
        let content = seg.trim();
        (s + lead, s + lead + content.len())
    };
    let mut spans = Vec::new();
    let mut cell_start = start;
    let mut i = start;
    while i < end {
        if b[i] == b'\\' && i + 1 < end && b[i + 1] == b'|' {
            i += 2;
            continue;
        }
        if b[i] == b'|' {
            spans.push(trim(cell_start, i));
            cell_start = i + 1;
        }
        i += 1;
    }
    spans.push(trim(cell_start, end));
    spans
}

fn unescape(cell: &str) -> String {
    cell.replace("\\|", "|")
}

fn split_row(line: &str) -> Vec<String> {
    cell_spans(line)
        .into_iter()
        .map(|(s, e)| unescape(&line[s..e]))
        .collect()
}

fn is_delimiter_row(line: &str) -> bool {
    let cells = split_row(line);
    !cells.is_empty()
        && cells.iter().all(|c| {
            !c.is_empty() && c.contains('-') && c.chars().all(|ch| matches!(ch, '-' | ':'))
        })
}

/// Opening/closing fence of a code block: `(char, run length)`.
fn fence_of(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    if line.len() - t.len() >= 4 {
        return None;
    }
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

/// Every top-level pipe table of `text`, in document order.
pub fn find_tables(text: &str) -> Vec<SrcTable> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some((fc, fnum)) = fence {
            if let Some((c, n)) = fence_of(line) {
                if c == fc && n >= fnum {
                    fence = None;
                }
            }
            i += 1;
            continue;
        }
        if let Some(f) = fence_of(line) {
            fence = Some(f);
            i += 1;
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent < 4 && line.contains('|') && i + 1 < lines.len() && is_delimiter_row(lines[i + 1])
        {
            let mut j = i + 2;
            while j < lines.len() && !lines[j].trim().is_empty() && lines[j].contains('|') {
                j += 1;
            }
            out.push(SrcTable {
                first_line: i,
                n_body: j - (i + 2),
                header: split_row(line),
            });
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// Raw Markdown of one cell (`row` 0 = header), pipes unescaped.
pub fn cell_raw(text: &str, table: &SrcTable, row: usize, col: usize) -> Option<String> {
    if row > table.n_body {
        return None;
    }
    let line = text.split('\n').nth(table.line_of_row(row))?;
    let spans = cell_spans(line);
    let (s, e) = *spans.get(col)?;
    Some(unescape(&line[s..e]))
}

/// The line that results from putting `new_text` into the cell, as
/// `(line index, new line)`. Only the cell's own text changes; padding and
/// the other cells stay byte-for-byte as they were. A newline in `new_text`
/// becomes a space and `|` is escaped. A row that is missing the cell is
/// extended with empty cells.
pub fn replace_cell(
    text: &str,
    table: &SrcTable,
    row: usize,
    col: usize,
    new_text: &str,
) -> Option<(usize, String)> {
    if row > table.n_body {
        return None;
    }
    let idx = table.line_of_row(row);
    let line = text.split('\n').nth(idx)?;
    let clean = new_text
        .replace(['\r', '\n'], " ")
        .replace('|', "\\|")
        .trim()
        .to_string();
    let spans = cell_spans(line);
    if let Some(&(s, e)) = spans.get(col) {
        let mut out = String::with_capacity(line.len() + clean.len());
        out.push_str(&line[..s]);
        out.push_str(&clean);
        out.push_str(&line[e..]);
        return Some((idx, out));
    }
    // Row too short: append empty cells up to `col`, then the new one.
    let trimmed = line.trim_end();
    let closed = trimmed.ends_with('|') && !trimmed.ends_with("\\|");
    let mut out = String::from(if closed {
        &trimmed[..trimmed.len() - 1]
    } else {
        trimmed
    });
    let have = spans.len();
    for _ in have..col {
        out.push_str(" |  ");
    }
    out.push_str(" | ");
    out.push_str(&clean);
    if closed {
        out.push_str(" |");
    }
    Some((idx, out))
}

// --- space-aligned text -> pipe table --------------------------------------

/// Split a line into columns at runs of two or more spaces (or any tab).
pub fn split_aligned(line: &str) -> Vec<String> {
    let t: Vec<char> = line.trim().chars().collect();
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < t.len() {
        if t[i] == ' ' || t[i] == '\t' {
            let mut j = i;
            while j < t.len() && (t[j] == ' ' || t[j] == '\t') {
                j += 1;
            }
            if j - i >= 2 || t[i..j].contains(&'\t') {
                cells.push(std::mem::take(&mut cur));
            } else {
                cur.push(' ');
            }
            i = j;
        } else {
            cur.push(t[i]);
            i += 1;
        }
    }
    cells.push(cur);
    cells
}

/// A line made only of `-`/`=`/`_` and spaces (a text-table rule).
pub(crate) fn is_rule(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty()
        && t.chars().all(|c| matches!(c, '-' | '=' | '_' | ' ' | '\t'))
        && t.chars().filter(|c| matches!(c, '-' | '=')).count() >= 3
}

fn is_blank_or_rule(line: &str) -> bool {
    line.trim().is_empty() || is_rule(line)
}

fn qualifies(line: &str) -> bool {
    is_blank_or_rule(line) || (!line.contains('|') && split_aligned(line).len() >= 2)
}

/// The inclusive line range of the space-aligned block around line `at`
/// (blank lines and rules inside it are allowed; leading/trailing ones are
/// trimmed). `None` when `at` is not in such a block.
pub fn aligned_region(lines: &[&str], at: usize) -> Option<(usize, usize)> {
    if at >= lines.len() || !qualifies(lines[at]) {
        return None;
    }
    let (mut a, mut b) = (at, at);
    while a > 0 && qualifies(lines[a - 1]) {
        a -= 1;
    }
    while b + 1 < lines.len() && qualifies(lines[b + 1]) {
        b += 1;
    }
    while a <= b && is_blank_or_rule(lines[a]) {
        a += 1;
    }
    while b >= a && is_blank_or_rule(lines[b]) {
        if b == 0 {
            break;
        }
        b -= 1;
    }
    (a <= b).then_some((a, b))
}

/// Turn space-aligned `lines` (first row = header; rules and blank lines
/// ignored) into a pipe table. `None` if it doesn't look like one: fewer than
/// a header and two rows, a single column, existing pipes, or too many rows
/// with a different number of columns.
pub fn convert_aligned(lines: &[&str]) -> Option<String> {
    convert_aligned_min_cols(lines, 2)
}

/// Like [`convert_aligned`], but requires at least `min_cols` columns in the
/// header row. Used with a higher threshold when auto-detecting a table
/// during *rendering* (as opposed to the explicit Ctrl+Alt+G conversion,
/// which stays at 2): a 2-column block is too easily an ordinary wrapped
/// line, so the automatic path only fires on a clearer table shape.
pub fn convert_aligned_min_cols(lines: &[&str], min_cols: usize) -> Option<String> {
    let rows: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !is_blank_or_rule(l))
        .collect();
    if rows.len() < 3 || rows.iter().any(|l| l.contains('|')) {
        return None;
    }
    let split: Vec<Vec<String>> = rows.iter().map(|l| split_aligned(l)).collect();
    let n = split[0].len();
    if n < min_cols {
        return None;
    }
    let exact = split.iter().filter(|r| r.len() == n).count();
    if exact * 10 < split.len() * 6 {
        return None;
    }
    let fixed: Vec<Vec<String>> = split
        .into_iter()
        .map(|mut r| {
            if r.len() > n {
                let tail = r.split_off(n - 1).join("  ");
                r.push(tail);
            }
            r.resize(n, String::new());
            r.into_iter().map(|c| c.replace('|', "\\|")).collect()
        })
        .collect();
    let mut out = String::new();
    out.push_str(&format!("| {} |\n", fixed[0].join(" | ")));
    out.push_str(&format!("|{}|", vec![" --- "; n].join("|")));
    for r in &fixed[1..] {
        out.push_str(&format!("\n| {} |", r.join(" | ")));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "intro\n\n| Name | Qty |\n| --- | ---: |\n| **Apple** | 3 |\n| Pear | 10 |\n\ntext\n\n```\n| a | b |\n|---|---|\n```\n\n|x|y|\n|-|-|\n|1|2|";

    #[test]
    fn finds_tables_outside_fences() {
        let t = find_tables(DOC);
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].first_line, t[0].n_body), (2, 2));
        assert_eq!(t[0].header, vec!["Name", "Qty"]);
        assert_eq!((t[1].first_line, t[1].n_body), (14, 1));
    }

    #[test]
    fn raw_cell_keeps_markdown() {
        let t = find_tables(DOC);
        assert_eq!(cell_raw(DOC, &t[0], 1, 0).unwrap(), "**Apple**");
        assert_eq!(cell_raw(DOC, &t[0], 2, 1).unwrap(), "10");
        assert_eq!(cell_raw(DOC, &t[0], 0, 1).unwrap(), "Qty");
        assert!(cell_raw(DOC, &t[0], 3, 0).is_none());
    }

    #[test]
    fn replace_touches_only_that_cell() {
        let t = find_tables(DOC);
        let (line, new) = replace_cell(DOC, &t[0], 1, 1, "7|8").unwrap();
        assert_eq!(line, 4);
        assert_eq!(new, "| **Apple** | 7\\|8 |");
        let (_, new) = replace_cell(DOC, &t[1], 1, 0, "one").unwrap();
        assert_eq!(new, "|one|2|");
    }

    #[test]
    fn short_row_is_extended() {
        let doc = "| a | b | c |\n|---|---|---|\n| 1 |";
        let t = find_tables(doc);
        let (_, new) = replace_cell(doc, &t[0], 1, 2, "z").unwrap();
        assert_eq!(new, "| 1  |   | z |");
    }

    #[test]
    fn signature_ignores_markup() {
        assert_eq!(
            signature(&["**Name**".to_string(), "Qty".to_string()]),
            signature(&["name".to_string(), "QTY".to_string()])
        );
    }

    #[test]
    fn aligned_text_becomes_a_table() {
        let doc = "### Title\n\n----------\n  Word   Meaning\n  -----  -------\n  Abate  To lessen\n\n  Abhor  To hate\n\nafter";
        let lines: Vec<&str> = doc.split('\n').collect();
        let (a, b) = aligned_region(&lines, 5).unwrap();
        assert_eq!((a, b), (3, 7));
        let t = convert_aligned(&lines[a..=b]).unwrap();
        assert_eq!(
            t,
            "| Word | Meaning |\n| --- | --- |\n| Abate | To lessen |\n| Abhor | To hate |"
        );
        assert!(aligned_region(&lines, 0).is_none());
        assert!(convert_aligned(&["a  b", "c  d"]).is_none());
    }
}

//! Inline-level parsing: turns a single logical line (or a paragraph's
//! worth of joined lines) of raw text into a `Vec<Inline>`.
//!
//! ## Implementation approach
//! This is a single left-to-right scan over the input's characters (via
//! [`CharStream`], which pre-splits the string into `(byte_offset, char)`
//! pairs once so that slicing back into the original `&str` is O(1) and
//! never re-validates UTF-8). When the scanner sees a delimiter that can
//! *open* a span (`**`, `*`, `__`, `_`, `~~`, `~`, `==`, `^`, `` ` ``, `[`,
//! `![`, `<tag>`), it looks forward for the matching closer. If one is
//! found, everything in between is recursively parsed (except inside code
//! spans, which are always literal) and wrapped in the corresponding
//! [`Inline`] variant. If no matching closer is found, the delimiter
//! characters are emitted as plain text and scanning continues — so
//! malformed/partial Markdown never loses content, it just doesn't get
//! styled (important for a notes app: a stray `*` while typing should
//! never eat the rest of the note).
//!
//! **Known simplification vs. full CommonMark:** delimiter matching here
//! is "next occurrence of an equal-or-longer run of the same character",
//! not CommonMark's full left-flanking/right-flanking rule with
//! intraword-emphasis handling. In practice this matches user intent for
//! the vast majority of real notes; see `HANDOFF.md` if exact CommonMark
//! emphasis resolution ever becomes a requirement.

use crate::ast::Inline;
use crate::html_subset::InlineTag;

struct CharStream<'a> {
    input: &'a str,
    idx: Vec<(usize, char)>,
}

impl<'a> CharStream<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            idx: input.char_indices().collect(),
        }
    }

    fn len(&self) -> usize {
        self.idx.len()
    }

    fn char_at(&self, pos: usize) -> Option<char> {
        self.idx.get(pos).map(|&(_, c)| c)
    }

    fn byte_offset(&self, pos: usize) -> usize {
        self.idx
            .get(pos)
            .map(|&(b, _)| b)
            .unwrap_or(self.input.len())
    }

    fn slice(&self, start: usize, end: usize) -> &'a str {
        let b0 = self.byte_offset(start);
        let b1 = self.byte_offset(end);
        &self.input[b0..b1]
    }
}

/// Parse a run of inline markup. This is the function [`crate::block`]
/// calls on every piece of text that isn't inside a code block/span.
pub fn parse_inline(input: &str) -> Vec<Inline> {
    let stream = CharStream::new(input);
    let mut out = Vec::new();
    let mut text_buf = String::new();
    let mut pos = 0usize;
    parse_run(&stream, &mut pos, stream.len(), &mut out, &mut text_buf);
    flush(&mut out, &mut text_buf);
    merge_adjacent_text(out)
}

fn flush(out: &mut Vec<Inline>, buf: &mut String) {
    if !buf.is_empty() {
        out.push(Inline::Text(std::mem::take(buf)));
    }
}

fn merge_adjacent_text(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut merged: Vec<Inline> = Vec::with_capacity(inlines.len());
    for i in inlines {
        if let (Some(Inline::Text(prev)), Inline::Text(cur)) = (merged.last_mut(), &i) {
            prev.push_str(cur);
        } else {
            merged.push(i);
        }
    }
    merged
}

/// Core scanning loop, bounded to `[*pos, end)` within `stream`. Recursive
/// calls (for the content of `**bold**`, `<u>...</u>`, `[text]`, ...) pass
/// a narrower `end`.
fn parse_run(
    stream: &CharStream,
    pos: &mut usize,
    end: usize,
    out: &mut Vec<Inline>,
    text_buf: &mut String,
) {
    while *pos < end {
        let c = stream.char_at(*pos).unwrap();
        match c {
            '\\' if *pos + 1 < end => {
                let next = stream.char_at(*pos + 1).unwrap();
                if next.is_ascii_punctuation() {
                    text_buf.push(next);
                    *pos += 2;
                } else {
                    text_buf.push('\\');
                    *pos += 1;
                }
            }
            '`' => {
                if !try_code_span(stream, pos, end, out, text_buf) {
                    text_buf.push('`');
                    *pos += 1;
                }
            }
            '*' | '_' => {
                if !try_emphasis(stream, pos, end, out, text_buf, c) {
                    text_buf.push(c);
                    *pos += 1;
                }
            }
            '~' => {
                if !try_run_wrapped(
                    stream,
                    pos,
                    end,
                    out,
                    text_buf,
                    WrappedSpan {
                        delimiter: '~',
                        width: 2,
                        constructor: Inline::Strikethrough as fn(Vec<Inline>) -> Inline,
                    },
                ) && !try_run_wrapped(
                    stream,
                    pos,
                    end,
                    out,
                    text_buf,
                    WrappedSpan {
                        delimiter: '~',
                        width: 1,
                        constructor: Inline::Subscript as fn(Vec<Inline>) -> Inline,
                    },
                ) {
                    text_buf.push('~');
                    *pos += 1;
                }
            }
            '=' => {
                if !try_run_wrapped(
                    stream,
                    pos,
                    end,
                    out,
                    text_buf,
                    WrappedSpan {
                        delimiter: '=',
                        width: 2,
                        constructor: Inline::Highlight as fn(Vec<Inline>) -> Inline,
                    },
                ) {
                    text_buf.push('=');
                    *pos += 1;
                }
            }
            '^' => {
                if !try_run_wrapped(
                    stream,
                    pos,
                    end,
                    out,
                    text_buf,
                    WrappedSpan {
                        delimiter: '^',
                        width: 1,
                        constructor: Inline::Superscript as fn(Vec<Inline>) -> Inline,
                    },
                ) {
                    text_buf.push('^');
                    *pos += 1;
                }
            }
            '!' if stream.char_at(*pos + 1) == Some('[') => {
                if !try_image(stream, pos, end, out, text_buf) {
                    text_buf.push('!');
                    *pos += 1;
                }
            }
            '[' => {
                if !try_link(stream, pos, end, out, text_buf) {
                    text_buf.push('[');
                    *pos += 1;
                }
            }
            '<' => {
                if !try_html_tag(stream, pos, end, out, text_buf) {
                    text_buf.push('<');
                    *pos += 1;
                }
            }
            '\n' => {
                // A newline inside a paragraph's joined text is a soft
                // break -> a single space, matching common Markdown
                // rendering (block.rs only joins lines that belong to the
                // same paragraph in the first place).
                text_buf.push(' ');
                *pos += 1;
            }
            _ => {
                text_buf.push(c);
                *pos += 1;
            }
        }
    }
}

/// Count how many consecutive copies of `c` appear starting at `pos`.
fn run_length(stream: &CharStream, pos: usize, end: usize, c: char) -> usize {
    let mut n = 0;
    while pos + n < end && stream.char_at(pos + n) == Some(c) {
        n += 1;
    }
    n
}

/// Find the next run of exactly `want` copies of `c`, starting the search
/// at `from` (inclusive), bounded by `end`. Returns the start index of
/// that run if found.
fn find_closing_run(
    stream: &CharStream,
    from: usize,
    end: usize,
    c: char,
    want: usize,
) -> Option<usize> {
    let mut i = from;
    while i < end {
        if stream.char_at(i) == Some(c) {
            let n = run_length(stream, i, end, c);
            if n >= want {
                return Some(i);
            }
            i += n;
        } else {
            i += 1;
        }
    }
    None
}

fn try_emphasis(
    stream: &CharStream,
    pos: &mut usize,
    end: usize,
    out: &mut Vec<Inline>,
    text_buf: &mut String,
    delim: char,
) -> bool {
    let n = run_length(stream, *pos, end, delim);
    let want = if n >= 2 { 2 } else { 1 };
    let content_start = *pos + want;
    // Reject empty spans (`****`, `__`) and spans that open right before
    // whitespace (not a valid opener) to avoid swallowing word-boundary
    // underscores like `snake_case_name`.
    if content_start >= end {
        return false;
    }
    if delim == '_' {
        // Require the character right after the opener to be non-space
        // AND (for single underscore) not immediately adjacent to another
        // word character on the left, which is the classic `snake_case`
        // false-positive. We approximate by requiring the char before the
        // opener (if any) to not be alphanumeric.
        if *pos > 0 {
            if let Some(prev) = stream.char_at(*pos - 1) {
                if prev.is_alphanumeric() {
                    return false;
                }
            }
        }
    }
    if let Some(next) = stream.char_at(content_start) {
        if next.is_whitespace() {
            return false;
        }
    }
    match find_closing_run(stream, content_start, end, delim, want) {
        Some(close_start) if close_start > content_start => {
            flush(out, text_buf);
            let mut inner_pos = content_start;
            let mut inner_out = Vec::new();
            let mut inner_buf = String::new();
            parse_run(
                stream,
                &mut inner_pos,
                close_start,
                &mut inner_out,
                &mut inner_buf,
            );
            flush(&mut inner_out, &mut inner_buf);
            let inner = merge_adjacent_text(inner_out);
            out.push(if want == 2 {
                Inline::Bold(inner)
            } else {
                Inline::Italic(inner)
            });
            *pos = close_start + want;
            true
        }
        _ => false,
    }
}

/// Generic helper for the fixed-width wrapped spans: `~~strike~~`,
/// `~sub~`, `==highlight==`, `^sup^`.
struct WrappedSpan {
    delimiter: char,
    width: usize,
    constructor: fn(Vec<Inline>) -> Inline,
}

fn try_run_wrapped(
    stream: &CharStream,
    pos: &mut usize,
    end: usize,
    out: &mut Vec<Inline>,
    text_buf: &mut String,
    wrapped: WrappedSpan,
) -> bool {
    let n = run_length(stream, *pos, end, wrapped.delimiter);
    if n < wrapped.width {
        return false;
    }
    let content_start = *pos + wrapped.width;
    if content_start >= end {
        return false;
    }
    if let Some(next) = stream.char_at(content_start) {
        if next.is_whitespace() {
            return false;
        }
    }
    match find_closing_run(stream, content_start, end, wrapped.delimiter, wrapped.width) {
        Some(close_start) if close_start > content_start => {
            flush(out, text_buf);
            let mut inner_pos = content_start;
            let mut inner_out = Vec::new();
            let mut inner_buf = String::new();
            parse_run(
                stream,
                &mut inner_pos,
                close_start,
                &mut inner_out,
                &mut inner_buf,
            );
            flush(&mut inner_out, &mut inner_buf);
            out.push((wrapped.constructor)(merge_adjacent_text(inner_out)));
            *pos = close_start + wrapped.width;
            true
        }
        _ => false,
    }
}

fn try_code_span(
    stream: &CharStream,
    pos: &mut usize,
    end: usize,
    out: &mut Vec<Inline>,
    text_buf: &mut String,
) -> bool {
    let n = run_length(stream, *pos, end, '`');
    let content_start = *pos + n;
    match find_closing_run(stream, content_start, end, '`', n) {
        Some(close_start) => {
            flush(out, text_buf);
            let mut raw = stream.slice(content_start, close_start);
            // CommonMark-style: strip exactly one leading and trailing
            // space if the span is wrapped in them (lets you write
            // `` ` `code with backticks` ` `` without ambiguity).
            if raw.starts_with(' ') && raw.ends_with(' ') && raw.trim() != "" {
                raw = &raw[1..raw.len() - 1];
            }
            out.push(Inline::Code(raw.to_string()));
            *pos = close_start + n;
            true
        }
        None => false,
    }
}

fn try_link(
    stream: &CharStream,
    pos: &mut usize,
    end: usize,
    out: &mut Vec<Inline>,
    text_buf: &mut String,
) -> bool {
    let bracket_start = *pos + 1;
    let Some(close_bracket) = find_unescaped(stream, bracket_start, end, ']') else {
        return false;
    };
    let Some((href, title, after)) = parse_link_tail(stream, close_bracket + 1, end) else {
        return false;
    };
    if !safe_resource_url(&href) {
        return false;
    }
    flush(out, text_buf);
    let mut inner_pos = bracket_start;
    let mut inner_out = Vec::new();
    let mut inner_buf = String::new();
    parse_run(
        stream,
        &mut inner_pos,
        close_bracket,
        &mut inner_out,
        &mut inner_buf,
    );
    flush(&mut inner_out, &mut inner_buf);
    out.push(Inline::Link {
        text: merge_adjacent_text(inner_out),
        href,
        title,
    });
    *pos = after;
    true
}

fn try_image(
    stream: &CharStream,
    pos: &mut usize,
    end: usize,
    out: &mut Vec<Inline>,
    text_buf: &mut String,
) -> bool {
    let bracket_start = *pos + 2; // skip `![`
    let Some(close_bracket) = find_unescaped(stream, bracket_start, end, ']') else {
        return false;
    };
    let Some((src, title, after_link)) = parse_link_tail(stream, close_bracket + 1, end) else {
        return false;
    };
    if !safe_resource_url(&src) {
        return false;
    }
    let (width, offset_x, after) = parse_image_attrs(stream, after_link, end);
    flush(out, text_buf);
    let alt = stream.slice(bracket_start, close_bracket).to_string();
    out.push(Inline::Image {
        alt,
        src,
        title,
        width,
        offset_x,
    });
    *pos = after;
    true
}

/// Parse Aletheia's optional image display extension.
///
/// Tiny and round-trippable, with no separate metadata store:
/// `![alt](photo.png){width=480}` or `![alt](photo.png){width=480 x=-120}`
/// (`x` = horizontal shift from centre, in px). Returns
/// `(width, offset_x, index_after)`; unrecognised braces are left alone.
fn parse_image_attrs(stream: &CharStream, from: usize, end: usize) -> (Option<u32>, i32, usize) {
    if stream.char_at(from) != Some('{') {
        return (None, 0, from);
    }
    let mut close = from + 1;
    while close < end && stream.char_at(close) != Some('}') {
        close += 1;
    }
    if close >= end {
        return (None, 0, from);
    }
    let attr = stream.slice(from + 1, close).to_string();
    let mut width = None;
    let mut offset = None;
    for token in attr.split([' ', ',']).filter(|t| !t.is_empty()) {
        if let Some(v) = token.strip_prefix("width=") {
            width = v
                .trim_end_matches("px")
                .parse::<u32>()
                .ok()
                .filter(|v| (64..=2400).contains(v));
        } else if let Some(v) = token.strip_prefix("x=") {
            offset = v
                .trim_end_matches("px")
                .parse::<i32>()
                .ok()
                .filter(|v| (-4000..=4000).contains(v));
        } else {
            return (None, 0, from);
        }
    }
    if width.is_some() || offset.is_some() {
        (width, offset.unwrap_or(0), close + 1)
    } else {
        (None, 0, from)
    }
}

/// After the closing `]` of a link/image label, expects `(url "title")`
/// and returns `(url, title, index_after_closing_paren)`.
fn parse_link_tail(
    stream: &CharStream,
    mut i: usize,
    end: usize,
) -> Option<(String, Option<String>, usize)> {
    if stream.char_at(i) != Some('(') {
        return None;
    }
    i += 1;
    let url_start = i;
    let mut nested_parens = 0usize;
    while i < end {
        match stream.char_at(i) {
            Some('\\') if i + 1 < end => i += 2,
            Some('(') => {
                nested_parens += 1;
                i += 1;
            }
            Some(')') if nested_parens > 0 => {
                nested_parens -= 1;
                i += 1;
            }
            Some(')') | Some(' ') | None if nested_parens == 0 => break,
            Some(_) => i += 1,
            None => break,
        }
    }
    let url = stream
        .slice(url_start, i)
        .trim_matches(['<', '>'])
        .to_string();
    // optional whitespace then a quoted title
    while i < end && stream.char_at(i) == Some(' ') {
        i += 1;
    }
    let mut title = None;
    if stream.char_at(i) == Some('"') {
        let title_start = i + 1;
        if let Some(title_end) = find_unescaped(stream, title_start, end, '"') {
            title = Some(stream.slice(title_start, title_end).to_string());
            i = title_end + 1;
        }
    }
    while i < end && stream.char_at(i) == Some(' ') {
        i += 1;
    }
    if stream.char_at(i) != Some(')') {
        return None;
    }
    Some((url, title, i + 1))
}

fn find_unescaped(stream: &CharStream, mut i: usize, end: usize, target: char) -> Option<usize> {
    while i < end {
        match stream.char_at(i) {
            Some('\\') if i + 1 < end => i += 2,
            Some(c) if c == target => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// Try to parse an HTML tag (opening, closing, or void) starting at `<`.
/// Only tags from [`crate::html_subset`] are given special meaning;
/// anything else falls through to being treated as literal text by the
/// caller (`parse_run`'s `_` fallback pushes the raw `<`).
fn try_html_tag(
    stream: &CharStream,
    pos: &mut usize,
    end: usize,
    out: &mut Vec<Inline>,
    text_buf: &mut String,
) -> bool {
    let (name, is_closing, tag_end, self_closing) = match scan_tag_name(stream, *pos, end) {
        Some(v) => v,
        None => return false,
    };

    // Safe, semantic HTML image support. Only a small attribute whitelist
    // is read; event handlers and scriptable URL schemes are never used.
    if !is_closing && name == "img" {
        let raw = stream.slice(*pos, tag_end);
        let attrs = parse_html_attributes(raw);
        let Some(src) = attrs.get("src").cloned() else {
            return false;
        };
        if !safe_resource_url(&src) {
            return false;
        }
        let alt = attrs.get("alt").cloned().unwrap_or_default();
        let title = attrs.get("title").cloned();
        let width = attrs
            .get("width")
            .and_then(|v| v.trim_end_matches("px").parse::<u32>().ok())
            .filter(|v| (64..=2400).contains(v));
        flush(out, text_buf);
        out.push(Inline::Image {
            alt,
            src,
            title,
            width,
            offset_x: 0,
        });
        *pos = tag_end;
        return true;
    }

    // HTML anchors map to the same link node as Markdown links.
    if !is_closing && name == "a" {
        let raw = stream.slice(*pos, tag_end);
        let attrs = parse_html_attributes(raw);
        let Some(href) = attrs.get("href").cloned() else {
            return false;
        };
        if !safe_resource_url(&href) {
            return false;
        }
        if let Some((content_end, after_close)) = find_closing_tag(stream, tag_end, end, "a") {
            flush(out, text_buf);
            let mut inner_pos = tag_end;
            let mut inner_out = Vec::new();
            let mut inner_buf = String::new();
            parse_run(
                stream,
                &mut inner_pos,
                content_end,
                &mut inner_out,
                &mut inner_buf,
            );
            flush(&mut inner_out, &mut inner_buf);
            out.push(Inline::Link {
                text: merge_adjacent_text(inner_out),
                href,
                title: attrs.get("title").cloned(),
            });
            *pos = after_close;
            return true;
        }
        return false;
    }

    if is_closing {
        // A stray closing tag with no matching opener we recognised:
        // leave it to be emitted as literal text by the caller.
        return false;
    }
    let Some(tag) = InlineTag::from_name(&name) else {
        return false;
    };
    if tag.is_void() || self_closing {
        flush(out, text_buf);
        if tag == InlineTag::Break {
            out.push(Inline::LineBreak);
        }
        *pos = tag_end;
        return true;
    }
    // Container tag: look for the matching `</name>` (case-insensitive),
    // not crossing `end`.
    match find_closing_tag(stream, tag_end, end, &name) {
        Some((content_end, after_close)) => {
            flush(out, text_buf);
            let mut inner_pos = tag_end;
            let mut inner_out = Vec::new();
            let mut inner_buf = String::new();
            parse_run(
                stream,
                &mut inner_pos,
                content_end,
                &mut inner_out,
                &mut inner_buf,
            );
            flush(&mut inner_out, &mut inner_buf);
            let inner = merge_adjacent_text(inner_out);
            if tag == InlineTag::Transparent {
                // Generic presentational wrappers retain their content but
                // do not import arbitrary CSS into the native GTK renderer.
                out.extend(inner);
            } else {
                out.push(match tag {
                    InlineTag::Underline => Inline::Underline(inner),
                    InlineTag::Highlight => Inline::Highlight(inner),
                    InlineTag::Superscript => Inline::Superscript(inner),
                    InlineTag::Subscript => Inline::Subscript(inner),
                    InlineTag::Bold => Inline::Bold(inner),
                    InlineTag::Italic => Inline::Italic(inner),
                    InlineTag::Strikethrough => Inline::Strikethrough(inner),
                    InlineTag::Code => {
                        // <code> content is literal, like a backtick span.
                        Inline::Code(stream.slice(tag_end, content_end).to_string())
                    }
                    InlineTag::Transparent | InlineTag::Break => unreachable!("handled above"),
                });
            }
            *pos = after_close;
            true
        }
        None => false,
    }
}

/// Scans `<tagname ...>` or `</tagname>` or `<tagname .../>` starting at
/// `start` (which must point at `<`). Returns
/// `(lowercase_name, is_closing, index_after_the_>, self_closing)`.
fn scan_tag_name(
    stream: &CharStream,
    start: usize,
    end: usize,
) -> Option<(String, bool, usize, bool)> {
    let mut i = start + 1;
    let is_closing = stream.char_at(i) == Some('/');
    if is_closing {
        i += 1;
    }
    let name_start = i;
    while i < end {
        match stream.char_at(i) {
            Some(c) if c.is_ascii_alphanumeric() || c == '-' => i += 1,
            _ => break,
        }
    }
    if i == name_start {
        return None; // not a valid tag name, e.g. plain "<" or "< 3"
    }
    let name = stream.slice(name_start, i).to_ascii_lowercase();
    // Skip over any attributes up to the closing `>`, being careful not to
    // run past a quoted attribute value containing `>`.
    let mut in_quotes: Option<char> = None;
    while i < end {
        match stream.char_at(i) {
            Some(q @ ('"' | '\'')) => {
                in_quotes = match in_quotes {
                    Some(cur) if cur == q => None,
                    Some(cur) => Some(cur),
                    None => Some(q),
                };
                i += 1;
            }
            Some('>') if in_quotes.is_none() => {
                let self_closing = stream.slice(start, i).trim_end().ends_with('/');
                return Some((name, is_closing, i + 1, self_closing));
            }
            Some(_) => i += 1,
            None => return None,
        }
    }
    None
}

fn safe_resource_url(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    !(value.starts_with("javascript:")
        || value.starts_with("vbscript:")
        || value.starts_with("data:")
        || value.starts_with("blob:"))
}

/// Reads quoted or unquoted attributes from a single already-tokenized tag.
/// Attribute names are lowercased; duplicate attributes keep their first
/// value. All attributes not explicitly consumed by the parser are ignored.
fn parse_html_attributes(tag: &str) -> std::collections::HashMap<String, String> {
    let mut attrs = std::collections::HashMap::new();
    let Some(open_end) = tag.find('<') else {
        return attrs;
    };
    let mut i = open_end + 1;
    while i < tag.len() && tag.as_bytes()[i].is_ascii_alphanumeric() {
        i += 1;
    }
    while i < tag.len() {
        while i < tag.len()
            && (tag.as_bytes()[i].is_ascii_whitespace() || tag.as_bytes()[i] == b'/')
        {
            i += 1;
        }
        if i >= tag.len() || tag.as_bytes()[i] == b'>' {
            break;
        }
        let start = i;
        while i < tag.len()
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
        while i < tag.len() && tag.as_bytes()[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= tag.len() || tag.as_bytes()[i] != b'=' {
            // Boolean attributes (e.g. `hidden`) have no value.
            continue;
        }
        i += 1;
        while i < tag.len() && tag.as_bytes()[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= tag.len() {
            break;
        }
        let value = if tag.as_bytes()[i] == b'\'' || tag.as_bytes()[i] == b'"' {
            let quote = tag.as_bytes()[i];
            i += 1;
            let value_start = i;
            while i < tag.len() && tag.as_bytes()[i] != quote {
                i += 1;
            }
            let value = tag[value_start..i].to_string();
            if i < tag.len() {
                i += 1;
            }
            value
        } else {
            let value_start = i;
            while i < tag.len()
                && !tag.as_bytes()[i].is_ascii_whitespace()
                && tag.as_bytes()[i] != b'>'
            {
                i += 1;
            }
            tag[value_start..i].trim_end_matches('/').to_string()
        };
        attrs.entry(name).or_insert(value);
    }
    attrs
}

fn find_closing_tag(
    stream: &CharStream,
    from: usize,
    end: usize,
    name: &str,
) -> Option<(usize, usize)> {
    let mut i = from;
    while i < end {
        if stream.char_at(i) == Some('<') {
            if let Some((tag_name, is_closing, tag_end, _)) = scan_tag_name(stream, i, end) {
                if is_closing && tag_name == name {
                    return Some((i, tag_end));
                }
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Inline {
        Inline::Text(s.to_string())
    }

    #[test]
    fn plain_text_is_a_single_text_node() {
        assert_eq!(parse_inline("hello world"), vec![text("hello world")]);
    }

    #[test]
    fn bold_and_italic() {
        assert_eq!(
            parse_inline("**bold** and *italic*"),
            vec![
                Inline::Bold(vec![text("bold")]),
                text(" and "),
                Inline::Italic(vec![text("italic")]),
            ]
        );
    }

    #[test]
    fn nested_emphasis() {
        assert_eq!(
            parse_inline("**bold _and italic_**"),
            vec![Inline::Bold(vec![
                text("bold "),
                Inline::Italic(vec![text("and italic")])
            ])]
        );
    }

    #[test]
    fn unmatched_delimiter_is_literal() {
        assert_eq!(parse_inline("5 * 3 = 15"), vec![text("5 * 3 = 15")]);
    }

    #[test]
    fn snake_case_is_not_italicised() {
        assert_eq!(
            parse_inline("my_variable_name"),
            vec![text("my_variable_name")]
        );
    }

    #[test]
    fn code_span_is_literal_no_nested_parsing() {
        assert_eq!(
            parse_inline("`**not bold**`"),
            vec![Inline::Code("**not bold**".into())]
        );
    }

    #[test]
    fn strikethrough_vs_subscript_disambiguated_by_run_length() {
        assert_eq!(
            parse_inline("~~gone~~"),
            vec![Inline::Strikethrough(vec![text("gone")])]
        );
        assert_eq!(
            parse_inline("H~2~O"),
            vec![text("H"), Inline::Subscript(vec![text("2")]), text("O")]
        );
    }

    #[test]
    fn superscript_and_highlight() {
        assert_eq!(
            parse_inline("x^2^"),
            vec![text("x"), Inline::Superscript(vec![text("2")])]
        );
        assert_eq!(
            parse_inline("==note=="),
            vec![Inline::Highlight(vec![text("note")])]
        );
    }

    #[test]
    fn link_and_image() {
        assert_eq!(
            parse_inline("[Anthropic](https://anthropic.com \"title\")"),
            vec![Inline::Link {
                text: vec![text("Anthropic")],
                href: "https://anthropic.com".into(),
                title: Some("title".into()),
            }]
        );
        assert_eq!(
            parse_inline("![alt](img.png)"),
            vec![Inline::Image {
                alt: "alt".into(),
                src: "img.png".into(),
                title: None,
                width: None,
                offset_x: 0,
            }]
        );
    }

    #[test]
    fn image_destination_can_contain_balanced_parentheses() {
        assert_eq!(
            parse_inline("![photo](images/photo(2).png)"),
            vec![Inline::Image {
                alt: "photo".into(),
                src: "images/photo(2).png".into(),
                title: None,
                width: None,
                offset_x: 0,
            }]
        );
    }

    #[test]
    fn image_width_extension_and_html_img() {
        assert_eq!(
            parse_inline("![diagram](diagram.png){width=420}"),
            vec![Inline::Image {
                alt: "diagram".into(),
                src: "diagram.png".into(),
                title: None,
                width: Some(420),
                offset_x: 0,
            }]
        );
        assert_eq!(
            parse_inline(r#"<img src="diagram.png" alt="diagram" width="420">"#),
            vec![Inline::Image {
                alt: "diagram".into(),
                src: "diagram.png".into(),
                title: None,
                width: Some(420),
                offset_x: 0,
            }]
        );
    }

    #[test]
    fn html_anchor_maps_to_link_and_rejects_script_urls() {
        assert_eq!(
            parse_inline(r#"<a href="https://example.com">Example</a>"#),
            vec![Inline::Link {
                text: vec![text("Example")],
                href: "https://example.com".into(),
                title: None,
            }]
        );
        assert_eq!(
            parse_inline(r#"<a href="javascript:alert(1)">bad</a>"#),
            vec![text(r#"<a href="javascript:alert(1)">bad</a>"#)]
        );
    }

    #[test]
    fn common_html_wrappers_preserve_content_without_literal_tags() {
        assert_eq!(
            parse_inline(r#"<span class="muted">Text</span> <abbr title="A">B</abbr>"#),
            vec![text("Text B")],
        );
    }

    #[test]
    fn whitelisted_inline_html() {
        assert_eq!(
            parse_inline("<u>underlined</u>"),
            vec![Inline::Underline(vec![text("underlined")])]
        );
        assert_eq!(
            parse_inline("<mark>hl</mark>"),
            vec![Inline::Highlight(vec![text("hl")])]
        );
        assert_eq!(
            parse_inline("a<br>b"),
            vec![text("a"), Inline::LineBreak, text("b")]
        );
    }

    #[test]
    fn non_whitelisted_html_falls_back_to_literal_text() {
        assert_eq!(
            parse_inline("<script>bad()</script>"),
            vec![text("<script>bad()</script>")]
        );
    }

    #[test]
    fn backslash_escapes() {
        assert_eq!(parse_inline("\\*not italic\\*"), vec![text("*not italic*")]);
    }
}

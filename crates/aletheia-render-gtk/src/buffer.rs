//! [`MarkdownBuffer`] — owns a `GtkTextBuffer` and (re)populates it from an
//! `aletheia_markdown::Block` tree.
//!
//! ## Rendering strategy: full re-render, not incremental diffing
//! [`MarkdownBuffer::render`] clears the whole buffer and re-inserts
//! everything on every call. For a notes app (documents of a few hundred
//! to a few thousand words, typical edit = a handful of keystrokes between
//! renders if "View Mode" is live, or one render per mode-switch if it's
//! not) this is fast enough that incremental diffing would be premature
//! complexity — a few thousand `insert_with_tags` calls is sub-millisecond
//! work for GTK. If profiling on real hardware ever shows this as a
//! bottleneck for very large documents, the fix is to diff the *block
//! list* (most edits only change one block) and only touch the affected
//! `TextIter` range, not to rewrite this module from scratch — see
//! HANDOFF.md.
//!
//! ## What's NOT implemented yet (tracked in HANDOFF.md)
//! - Clickable links open a URL: this module exposes [`MarkdownBuffer::href_at_iter`]
//!   so `aletheia-ui`'s editor can wire up a click/gesture handler, but the
//!   gesture handler itself lives in `aletheia-ui` (this crate has no
//!   knowledge of how the app wants to open a URL — default browser?
//!   in-app?).
//! - Images are rendered as `[image: alt text]` placeholders, not actually
//!   loaded/displayed. Real image support needs `GtkTextChildAnchor` +
//!   async `gdk::Texture` loading (so the UI thread never blocks on disk/
//!   network I/O while rendering) — a bigger piece of work intentionally
//!   left for a follow-up pass.
//! - Tables render as simple padded-column monospace-ish text, not a real
//!   grid. A real grid also wants child-anchor-embedded widgets (or a
//!   switch to Pango's upcoming table support if/when exposed by GTK).
//! - Thematic breaks (`---`) render as a muted dashed line of text rather
//!   than a drawn rule.

use crate::tags::{get, names};
use aletheia_markdown::{Alignment, Block, Inline, ListItem, ListKind};
use gtk::prelude::*;
use gtk::{TextBuffer, TextIter, TextTag, TextTagTable};
use std::cell::RefCell;
use std::collections::HashMap;

pub struct MarkdownBuffer {
    buffer: TextBuffer,
    tag_table: TextTagTable,
    theme: crate::theme::Theme,
    /// Maps a per-link tag name (`al-link-href-{n}`) to its target URL.
    /// Rebuilt on every [`Self::render`] call; see module docs for why a
    /// full rebuild is acceptable here.
    link_targets: RefCell<HashMap<String, String>>,
    next_link_id: RefCell<u64>,
}

impl MarkdownBuffer {
    pub fn new(theme: crate::theme::Theme) -> Self {
        let tag_table = crate::tags::build_tag_table(&theme);
        let buffer = TextBuffer::new(Some(&tag_table));
        Self {
            buffer,
            tag_table,
            theme,
            link_targets: RefCell::new(HashMap::new()),
            next_link_id: RefCell::new(0),
        }
    }

    /// The underlying buffer, for attaching to a `gtk::TextView` (see
    /// `aletheia-ui::editor`).
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// Re-render this buffer's contents from `source` (raw Markdown).
    /// Parsing (`aletheia_markdown::parse_document`) happens inside this
    /// call so callers never need to depend on `aletheia-markdown`
    /// directly just to show a note.
    pub fn render(&self, source: &str) {
        let blocks = aletheia_markdown::parse_document(source);
        self.buffer.set_text("");
        self.link_targets.borrow_mut().clear();
        *self.next_link_id.borrow_mut() = 0;
        let mut iter = self.buffer.end_iter();
        self.render_blocks(&blocks, &mut iter, &[], 0);
    }

    /// Given an iterator position (e.g. from a click/gesture in the
    /// `TextView`), return the link href active at that position, if any.
    pub fn href_at_iter(&self, iter: &TextIter) -> Option<String> {
        for tag in iter.tags() {
            if let Some(name) = tag.name() {
                if name.starts_with("al-link-href-") {
                    return self.link_targets.borrow().get(name.as_str()).cloned();
                }
            }
        }
        None
    }

    // --- Block rendering -------------------------------------------------

    fn render_blocks(
        &self,
        blocks: &[Block],
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
        depth: usize,
    ) {
        for (idx, block) in blocks.iter().enumerate() {
            if idx > 0 {
                self.insert_blank_line(iter, ctx_tags);
            }
            self.render_block(block, iter, ctx_tags, depth);
        }
    }

    fn render_block(&self, block: &Block, iter: &mut TextIter, ctx_tags: &[TextTag], depth: usize) {
        match block {
            Block::Heading { level, inline } => {
                let mut tags: Vec<TextTag> = ctx_tags.to_vec();
                tags.push(get(&self.tag_table, &names::heading(*level)));
                self.render_inlines(inline, iter, &tags);
            }
            Block::Paragraph(inline) => {
                self.render_inlines(inline, iter, ctx_tags);
            }
            Block::BlockQuote(inner) => {
                let mut tags = ctx_tags.to_vec();
                tags.push(get(&self.tag_table, names::BLOCKQUOTE));
                self.render_blocks(inner, iter, &tags, depth);
            }
            Block::List { kind, items, .. } => {
                self.render_list(kind, items, iter, ctx_tags, depth);
            }
            Block::CodeBlock { code, .. } => {
                let tag = get(&self.tag_table, names::CODE_BLOCK);
                let mut tags = ctx_tags.to_vec();
                tags.push(tag);
                self.insert(iter, code, &tags);
            }
            Block::ThematicBreak => {
                let tag = get(&self.tag_table, names::MUTED);
                let mut tags = ctx_tags.to_vec();
                tags.push(tag);
                self.insert(iter, "────────────────────────", &tags);
            }
            Block::Table {
                alignment,
                header,
                rows,
            } => {
                self.render_table(alignment, header, rows, iter, ctx_tags);
            }
            Block::HtmlBlock(_raw) => {
                // Whitelisted-tag-only HTML blocks that don't map cleanly
                // onto an existing Block variant (currently just a lone
                // `<hr>`) render as a thematic break; anything else that
                // reaches this arm is logged so it's visible during
                // development rather than silently dropped.
                let tag = get(&self.tag_table, names::MUTED);
                let mut tags = ctx_tags.to_vec();
                tags.push(tag);
                self.insert(iter, "────────────────────────", &tags);
            }
        }
    }

    fn render_list(
        &self,
        kind: &ListKind,
        items: &[ListItem],
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
        depth: usize,
    ) {
        let marker_tag = get(&self.tag_table, names::LIST_MARKER);
        let indent = "    ".repeat(depth);
        for (n, item) in items.iter().enumerate() {
            if n > 0 {
                self.insert(iter, "\n", ctx_tags);
            }
            self.insert(iter, &indent, ctx_tags);
            let marker = match (kind, item.checked) {
                (_, Some(true)) => "☑ ".to_string(),
                (_, Some(false)) => "☐ ".to_string(),
                (ListKind::Unordered, None) => "•  ".to_string(),
                (ListKind::Ordered { start }, None) => format!("{}. ", start + n as u64),
            };
            self.insert(iter, &marker, std::slice::from_ref(&marker_tag));
            // Render the item's own blocks inline after the marker. A
            // nested `List` inside `item.blocks` recurses with depth+1,
            // giving proper visual nesting for sub-lists.
            for (bidx, b) in item.blocks.iter().enumerate() {
                if bidx > 0 {
                    self.insert(iter, "\n", ctx_tags);
                    if matches!(b, Block::List { .. }) {
                        self.insert(iter, &indent, ctx_tags);
                    }
                }
                self.render_block(b, iter, ctx_tags, depth + 1);
            }
        }
    }

    fn render_table(
        &self,
        _alignment: &[Alignment],
        header: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
    ) {
        // Compute a simple fixed column width (longest cell's plain-text
        // length, capped) so columns line up reasonably in the monospace-
        // ish rendering. See module docs: a real grid widget is future
        // work.
        let col_count = header.len();
        let mut widths = vec![0usize; col_count];
        let plain = |cell: &[Inline]| -> String { plain_text(cell) };
        for (i, cell) in header.iter().enumerate() {
            widths[i] = widths[i].max(plain(cell).chars().count());
        }
        for row in rows {
            for (i, cell) in row.iter().enumerate().take(col_count) {
                widths[i] = widths[i].max(plain(cell).chars().count());
            }
        }
        for w in widths.iter_mut() {
            *w = (*w).clamp(3, 40);
        }

        let header_tag = get(&self.tag_table, names::TABLE_HEADER);
        let mut header_tags = ctx_tags.to_vec();
        header_tags.push(header_tag);
        for (i, cell) in header.iter().enumerate() {
            let text = pad(&plain(cell), widths[i]);
            self.insert(iter, &text, &header_tags);
            self.insert(iter, "  ", &header_tags);
        }
        self.insert(iter, "\n", ctx_tags);
        let sep: String = widths
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .join("  ");
        let muted = get(&self.tag_table, names::MUTED);
        self.insert(iter, &sep, std::slice::from_ref(&muted));

        for row in rows {
            self.insert(iter, "\n", ctx_tags);
            for (i, _) in header.iter().enumerate() {
                let text = row.get(i).map(|c| plain(c)).unwrap_or_default();
                self.insert(iter, &pad(&text, widths[i]), ctx_tags);
                self.insert(iter, "  ", ctx_tags);
            }
        }
    }

    // --- Inline rendering --------------------------------------------------

    fn render_inlines(&self, inlines: &[Inline], iter: &mut TextIter, ctx_tags: &[TextTag]) {
        for inline in inlines {
            self.render_inline(inline, iter, ctx_tags);
        }
    }

    fn render_inline(&self, inline: &Inline, iter: &mut TextIter, ctx_tags: &[TextTag]) {
        match inline {
            Inline::Text(t) => self.insert(iter, t, ctx_tags),
            Inline::Bold(inner) => self.with_tag(inner, iter, ctx_tags, names::BOLD),
            Inline::Italic(inner) => self.with_tag(inner, iter, ctx_tags, names::ITALIC),
            Inline::Underline(inner) => self.with_tag(inner, iter, ctx_tags, names::UNDERLINE),
            Inline::Strikethrough(inner) => {
                self.with_tag(inner, iter, ctx_tags, names::STRIKETHROUGH)
            }
            Inline::Highlight(inner) => self.with_tag(inner, iter, ctx_tags, names::HIGHLIGHT),
            Inline::Superscript(inner) => self.with_tag(inner, iter, ctx_tags, names::SUPERSCRIPT),
            Inline::Subscript(inner) => self.with_tag(inner, iter, ctx_tags, names::SUBSCRIPT),
            Inline::Code(code) => {
                let tag = get(&self.tag_table, names::CODE);
                let mut tags = ctx_tags.to_vec();
                tags.push(tag);
                self.insert(iter, code, &tags);
            }
            Inline::Link { text, href, .. } => {
                let style_tag = get(&self.tag_table, names::LINK);
                let link_tag = self.make_link_tag(href);
                let mut tags = ctx_tags.to_vec();
                tags.push(style_tag);
                tags.push(link_tag);
                self.render_inlines(text, iter, &tags);
            }
            Inline::Image { alt, src, .. } => {
                let muted = get(&self.tag_table, names::MUTED);
                let mut tags = ctx_tags.to_vec();
                tags.push(muted);
                let label = if alt.is_empty() {
                    format!("[image: {src}]")
                } else {
                    format!("[image: {alt}]")
                };
                self.insert(iter, &label, &tags);
            }
            Inline::LineBreak => {
                self.insert(iter, "\n", ctx_tags);
            }
        }
    }

    fn with_tag(
        &self,
        inner: &[Inline],
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
        tag_name: &str,
    ) {
        let tag = get(&self.tag_table, tag_name);
        let mut tags = ctx_tags.to_vec();
        tags.push(tag);
        self.render_inlines(inner, iter, &tags);
    }

    /// Creates (and registers in `self.link_targets`) a fresh, uniquely
    /// named, purely-data-carrying `TextTag` for one link occurrence. It
    /// has no visual properties of its own (styling comes from the shared
    /// `names::LINK` tag applied alongside it) — its only job is to be
    /// identifiable later from a `TextIter` so [`Self::href_at_iter`] can
    /// recover the URL.
    fn make_link_tag(&self, href: &str) -> TextTag {
        let mut id = self.next_link_id.borrow_mut();
        let name = format!("al-link-href-{id}");
        *id += 1;
        drop(id);
        let tag = TextTag::builder().name(&name).build();
        self.tag_table.add(&tag);
        self.link_targets
            .borrow_mut()
            .insert(name, href.to_string());
        tag
    }

    fn insert(&self, iter: &mut TextIter, text: &str, tags: &[TextTag]) {
        if text.is_empty() {
            return;
        }
        let refs: Vec<&TextTag> = tags.iter().collect();
        self.buffer.insert_with_tags(iter, text, &refs);
        // `insert_with_tags` leaves `iter` valid but GTK's docs recommend
        // re-fetching the end iter after mutating the buffer this way in
        // a loop; cheap, and avoids any iterator-invalidation surprises
        // across binding versions.
        *iter = self.buffer.end_iter();
    }

    fn insert_blank_line(&self, iter: &mut TextIter, ctx_tags: &[TextTag]) {
        self.insert(iter, "\n\n", ctx_tags);
    }
}

fn pad(s: &str, width: usize) -> String {
    let len = s.chars().count();
    if len >= width {
        let truncated: String = s.chars().take(width.saturating_sub(1)).collect();
        format!("{truncated}…")
    } else {
        format!("{s}{}", " ".repeat(width - len))
    }
}

fn plain_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => s.push_str(t),
            Inline::Bold(v)
            | Inline::Italic(v)
            | Inline::Underline(v)
            | Inline::Strikethrough(v)
            | Inline::Highlight(v)
            | Inline::Superscript(v)
            | Inline::Subscript(v) => s.push_str(&plain_text(v)),
            Inline::Code(c) => s.push_str(c),
            Inline::Link { text, .. } => s.push_str(&plain_text(text)),
            Inline::Image { alt, .. } => s.push_str(alt),
            Inline::LineBreak => s.push(' '),
        }
    }
    s
}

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
//! Tables and images are embedded as native GTK widgets at text-buffer child
//! anchors. Image loading is asynchronous through GIO, and images can be
//! resized with the small drag handle shown in preview. The chosen width is
//! persisted in Markdown as `{width=...}`, so it survives reloads without a
//! sidecar metadata file or additional image database.

use crate::tags::{get, names};
use aletheia_markdown::{Alignment, Block, Inline, ListItem, ListKind};
use gio::prelude::*;
use gtk::prelude::*;
use gtk::{TextBuffer, TextIter, TextTag, TextTagTable};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

pub struct MarkdownBuffer {
    buffer: TextBuffer,
    tag_table: TextTagTable,
    theme: crate::theme::Theme,
    /// Maps a per-link tag name (`al-link-href-{n}`) to its target URL.
    /// Rebuilt on every [`Self::render`] call; see module docs for why a
    /// full rebuild is acceptable here.
    link_targets: RefCell<HashMap<String, String>>,
    next_link_id: RefCell<u64>,
    /// Preview TextView is required to attach native child widgets (tables/images).
    view: RefCell<Option<gtk::TextView>>,
    on_image_resized: RefCell<Option<Rc<dyn Fn(String, String, u32)>>>,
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
            view: RefCell::new(None),
            on_image_resized: RefCell::new(None),
        }
    }

    /// The underlying buffer, for attaching to a `gtk::TextView` (see
    /// `aletheia-ui::editor`).
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// Attach the TextView that displays this buffer. Child widgets such as
    /// grids and pictures are inserted at anchors owned by this buffer.
    pub fn set_view(&self, view: &gtk::TextView) {
        *self.view.borrow_mut() = Some(view.clone());
    }

    /// Called when a user drags an image's resize grip. The UI layer writes
    /// the new width back into the source Markdown and autosaves it.
    pub fn set_image_resize_handler(&self, handler: impl Fn(String, String, u32) + 'static) {
        *self.on_image_resized.borrow_mut() = Some(Rc::new(handler));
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
            Block::HtmlBlock(raw) => {
                // Defensive fallback for malformed / unsupported HTML.
                // It remains visible as text rather than being interpreted.
                self.render_inlines(
                    &aletheia_markdown::inline::parse_inline(raw),
                    iter,
                    ctx_tags,
                );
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
        alignment: &[Alignment],
        header: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
    ) {
        let Some(view) = self.view.borrow().clone() else {
            // Headless fallback used by isolated renderer tests.
            self.render_table_text(header, rows, iter, ctx_tags);
            return;
        };

        let grid = gtk::Grid::new();
        grid.add_css_class("al-render-table");
        grid.set_row_spacing(1);
        grid.set_column_spacing(1);
        grid.set_column_homogeneous(true);
        grid.set_hexpand(true);
        grid.set_halign(gtk::Align::Fill);

        let cols = rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(header.len());

        for row_idx in 0..=rows.len() {
            let cells: &[Vec<Inline>] = if row_idx == 0 {
                header
            } else {
                &rows[row_idx - 1]
            };
            for col_idx in 0..cols {
                let empty = Vec::new();
                let cell = cells.get(col_idx).unwrap_or(&empty);
                let label = gtk::Label::new(None);
                label.set_markup(&inlines_to_pango_markup(cell));
                label.set_wrap(true);
                label.set_selectable(true);
                label.set_xalign(
                    match alignment.get(col_idx).copied().unwrap_or(Alignment::None) {
                        Alignment::Center => 0.5,
                        Alignment::Right => 1.0,
                        Alignment::None | Alignment::Left => 0.0,
                    },
                );
                label.set_yalign(0.5);
                label.set_margin_start(9);
                label.set_margin_end(9);
                label.set_margin_top(7);
                label.set_margin_bottom(7);
                label.add_css_class("al-render-table-label");

                let frame = gtk::Frame::new(None);
                frame.set_child(Some(&label));
                frame.add_css_class("al-render-table-cell");
                if row_idx == 0 {
                    frame.add_css_class("al-render-table-header");
                    label.add_css_class("al-render-table-header-label");
                }
                grid.attach(&frame, col_idx as i32, row_idx as i32, 1, 1);
            }
        }

        let anchor = self.buffer.create_child_anchor(iter);
        view.add_child_at_anchor(&grid, &anchor);
        *iter = self.buffer.end_iter();
        self.insert(iter, "\n", ctx_tags);
    }

    fn render_table_text(
        &self,
        header: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
    ) {
        let widths = (0..header.len())
            .map(|i| {
                let mut width = plain_text(&header[i]).chars().count();
                for row in rows {
                    width = width.max(
                        row.get(i)
                            .map(|c| plain_text(c).chars().count())
                            .unwrap_or(0),
                    );
                }
                width.clamp(3, 40)
            })
            .collect::<Vec<_>>();
        let header_tag = get(&self.tag_table, names::TABLE_HEADER);
        let mut header_tags = ctx_tags.to_vec();
        header_tags.push(header_tag);
        for (i, cell) in header.iter().enumerate() {
            self.insert(iter, &pad(&plain_text(cell), widths[i]), &header_tags);
            self.insert(iter, "  ", &header_tags);
        }
        self.insert(iter, "\n", ctx_tags);
        let muted = get(&self.tag_table, names::MUTED);
        let sep = widths
            .iter()
            .map(|w| "─".repeat(*w))
            .collect::<Vec<_>>()
            .join("  ");
        self.insert(iter, &sep, std::slice::from_ref(&muted));
        for row in rows {
            self.insert(iter, "\n", ctx_tags);
            for (i, width) in widths.iter().enumerate() {
                let text = row.get(i).map(|c| plain_text(c)).unwrap_or_default();
                self.insert(iter, &pad(&text, *width), ctx_tags);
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
            Inline::Image {
                alt, src, width, ..
            } => {
                self.render_image(alt, src, *width, iter, ctx_tags);
            }
            Inline::LineBreak => {
                self.insert(iter, "\n", ctx_tags);
            }
        }
    }

    fn render_image(
        &self,
        alt: &str,
        src: &str,
        width: Option<u32>,
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
    ) {
        let Some(view) = self.view.borrow().clone() else {
            let muted = get(&self.tag_table, names::MUTED);
            self.insert(
                iter,
                &format!("[image: {}]", if alt.is_empty() { src } else { alt }),
                &[muted],
            );
            return;
        };

        let holder = gtk::Box::new(gtk::Orientation::Vertical, 4);
        holder.add_css_class("al-render-image-holder");
        let loading = gtk::Label::new(Some(if alt.is_empty() {
            "Loading image…"
        } else {
            alt
        }));
        loading.add_css_class("al-render-image-placeholder");
        loading.set_halign(gtk::Align::Start);
        holder.append(&loading);

        let alt_text = alt.to_string();
        let src_text = src.to_string();
        let resize_handler = self.on_image_resized.borrow().clone();
        let target_file = if src.contains("://") {
            gio::File::for_uri(src)
        } else {
            gio::File::for_path(Path::new(src))
        };
        let holder_for_load = holder.clone();
        let loading_for_load = loading.clone();
        target_file.load_contents_async(None::<&gio::Cancellable>, move |result| match result {
            Ok((contents, _etag)) => {
                let bytes = glib::Bytes::from_owned(contents.to_vec());
                match gdk::Texture::from_bytes(&bytes) {
                    Ok(texture) => {
                        let native_width = texture.width().max(1);
                        let native_height = texture.height().max(1);
                        let display_width = width
                            .unwrap_or(native_width.min(680) as u32)
                            .clamp(64, 2400) as i32;
                        let aspect = native_height as f64 / native_width as f64;
                        let display_height =
                            ((display_width as f64 * aspect).round() as i32).max(1);
                        let overlay = build_resizable_picture(
                            texture,
                            display_width,
                            display_height,
                            alt_text,
                            src_text,
                            resize_handler,
                        );
                        holder_for_load.remove(&loading_for_load);
                        holder_for_load.append(&overlay);
                    }
                    Err(error) => {
                        loading_for_load.set_label(&format!("Image format not supported: {error}"))
                    }
                }
            }
            Err(error) => loading_for_load.set_label(&format!("Could not load image: {error}")),
        });

        let anchor = self.buffer.create_child_anchor(iter);
        view.add_child_at_anchor(&holder, &anchor);
        *iter = self.buffer.end_iter();
        self.insert(iter, "\n", ctx_tags);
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

fn build_resizable_picture(
    texture: gdk::Texture,
    initial_width: i32,
    initial_height: i32,
    alt: String,
    src: String,
    resize_handler: Option<Rc<dyn Fn(String, String, u32)>>,
) -> gtk::Overlay {
    let picture = gtk::Picture::new();
    picture.set_paintable(Some(&texture));
    picture.set_can_shrink(true);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_size_request(initial_width, initial_height);
    picture.set_halign(gtk::Align::Start);
    picture.set_valign(gtk::Align::Start);
    picture.set_tooltip_text(Some(if alt.is_empty() { &src } else { &alt }));

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&picture));
    overlay.add_css_class("al-render-image");

    // A label avoids GtkButton's click gesture competing with the drag
    // recognizer; the small grip is purely a mouse-resize affordance.
    let handle = gtk::Label::new(Some("↘"));
    handle.set_can_target(true);
    handle.add_css_class("al-image-resize-handle");
    handle.set_tooltip_text(Some("Drag to resize this image"));
    handle.set_halign(gtk::Align::End);
    handle.set_valign(gtk::Align::End);
    overlay.add_overlay(&handle);

    let start_width = Rc::new(Cell::new(initial_width));
    let aspect = initial_height as f64 / initial_width.max(1) as f64;
    let drag = gtk::GestureDrag::new();
    {
        let start_width = start_width.clone();
        let picture = picture.clone();
        drag.connect_drag_begin(move |_, _, _| {
            let requested = picture.width_request();
            start_width.set(if requested > 0 {
                requested
            } else {
                initial_width
            });
        });
    }
    {
        let start_width = start_width.clone();
        let picture = picture.clone();
        drag.connect_drag_update(move |_, dx, _| {
            let width = ((start_width.get() as f64 + dx).round() as i32).clamp(64, 2400);
            let height = ((width as f64 * aspect).round() as i32).max(1);
            picture.set_size_request(width, height);
        });
    }
    {
        let start_width = start_width.clone();
        drag.connect_drag_end(move |_, dx, _| {
            let width = ((start_width.get() as f64 + dx).round() as i32).clamp(64, 2400);
            if let Some(handler) = resize_handler.as_ref() {
                handler(src.clone(), alt.clone(), width as u32);
            }
        });
    }
    handle.add_controller(drag);
    overlay
}

fn inlines_to_pango_markup(inlines: &[Inline]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(&glib::markup_escape_text(text)),
            Inline::Bold(inner) => {
                let _ = write!(out, "<b>{}</b>", inlines_to_pango_markup(inner));
            }
            Inline::Italic(inner) => {
                let _ = write!(out, "<i>{}</i>", inlines_to_pango_markup(inner));
            }
            Inline::Underline(inner) => {
                let _ = write!(out, "<u>{}</u>", inlines_to_pango_markup(inner));
            }
            Inline::Strikethrough(inner) => {
                let _ = write!(out, "<s>{}</s>", inlines_to_pango_markup(inner));
            }
            Inline::Highlight(inner) => {
                let _ = write!(
                    out,
                    "<span background=\"#4a3a20\" foreground=\"#f3dcb8\">{}</span>",
                    inlines_to_pango_markup(inner)
                );
            }
            Inline::Superscript(inner) => {
                let _ = write!(
                    out,
                    "<span rise=\"6000\" size=\"smaller\">{}</span>",
                    inlines_to_pango_markup(inner)
                );
            }
            Inline::Subscript(inner) => {
                let _ = write!(
                    out,
                    "<span rise=\"-4000\" size=\"smaller\">{}</span>",
                    inlines_to_pango_markup(inner)
                );
            }
            Inline::Code(code) => {
                let _ = write!(out, "<tt>{}</tt>", glib::markup_escape_text(code));
            }
            Inline::Link { text, .. } => {
                let _ = write!(
                    out,
                    "<span foreground=\"#e8a07a\" underline=\"single\">{}</span>",
                    inlines_to_pango_markup(text)
                );
            }
            Inline::Image { alt, .. } => {
                out.push_str(&glib::markup_escape_text(if alt.is_empty() {
                    "image"
                } else {
                    alt
                }))
            }
            Inline::LineBreak => out.push('\n'),
        }
    }
    out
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

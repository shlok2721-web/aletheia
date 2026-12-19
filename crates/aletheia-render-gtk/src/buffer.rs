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

use crate::layout::{self, MIN_COL_WIDTH};
use crate::tags::{get, names};
use aletheia_markdown::{Alignment, Block, Inline, ListItem, ListKind};
use gio::prelude::*;
use gtk::prelude::*;
use gtk::{TextBuffer, TextIter, TextTag, TextTagTable};
use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

type ImageResizeHandler = Rc<dyn Fn(String, String, u32, i32)>;
type FitHook = Rc<dyn Fn(i32)>;
type FitHooks = Rc<RefCell<Vec<FitHook>>>;
type PlaceCallback = Rc<dyn Fn()>;
type PlaceSlot = Rc<RefCell<Option<PlaceCallback>>>;

pub struct MarkdownBuffer {
    buffer: TextBuffer,
    tag_table: TextTagTable,
    /// Maps a per-link tag name (`al-link-href-{n}`) to its target URL.
    /// Rebuilt on every [`Self::render`] call; see module docs for why a
    /// full rebuild is acceptable here.
    link_targets: RefCell<HashMap<String, String>>,
    next_link_id: RefCell<u64>,
    /// Preview TextView is required to attach native child widgets (tables/images).
    view: RefCell<Option<gtk::TextView>>,
    on_image_resized: RefCell<Option<ImageResizeHandler>>,
    /// Callbacks that re-fit full-width child widgets (tables, rules) to
    /// the visible text width. Driven by a tick callback on the view, so
    /// they follow window resizes, pane drags and zoom changes live.
    fit_hooks: FitHooks,
    /// Last width handed to `fit_hooks` (-1 = force a refresh next tick).
    last_avail: Rc<Cell<i32>>,
    /// Column widths the user dragged, keyed by table identity, so a
    /// re-render (mode switch, autosave) keeps them for this session.
    col_memory: Rc<RefCell<HashMap<u64, Vec<i32>>>>,
    table_counter: Cell<usize>,
}

impl MarkdownBuffer {
    pub fn new(theme: crate::theme::Theme) -> Self {
        let tag_table = crate::tags::build_tag_table(&theme);
        let buffer = TextBuffer::new(Some(&tag_table));
        Self {
            buffer,
            tag_table,
            link_targets: RefCell::new(HashMap::new()),
            next_link_id: RefCell::new(0),
            view: RefCell::new(None),
            on_image_resized: RefCell::new(None),
            fit_hooks: Rc::default(),
            last_avail: Rc::new(Cell::new(-1)),
            col_memory: Rc::default(),
            table_counter: Cell::new(0),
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

        // Keep tables / rules exactly as wide as the visible text area.
        // A tick callback is the cheap, reliable way to notice width changes
        // in GTK4 (there is no size-allocate signal); it returns immediately
        // when the width is unchanged.
        let hooks = self.fit_hooks.clone();
        let last = self.last_avail.clone();
        view.add_tick_callback(move |v, _| {
            let avail = Self::avail_for(v);
            if avail > 0 && avail != last.get() {
                last.set(avail);
                let hooks: Vec<_> = hooks.borrow().clone();
                for hook in hooks {
                    hook(avail);
                }
            }
            glib::ControlFlow::Continue
        });
    }

    /// Pixels available to a full-width child widget inside `view`.
    fn avail_for(view: &gtk::TextView) -> i32 {
        (view.width() - view.left_margin() - view.right_margin() - 4).max(0)
    }

    fn current_avail(&self) -> i32 {
        if let Some(view) = self.view.borrow().as_ref() {
            let a = Self::avail_for(view);
            if a > 0 {
                return a;
            }
        }
        // Not allocated yet (first render before the widget is mapped); the
        // tick callback corrects this on the next frame.
        let last = self.last_avail.get();
        if last > 0 {
            last
        } else {
            720
        }
    }

    /// Called when a user drags an image's resize grip. The UI layer writes
    /// the new width back into the source Markdown and autosaves it.
    pub fn set_image_resize_handler(&self, handler: impl Fn(String, String, u32, i32) + 'static) {
        *self.on_image_resized.borrow_mut() = Some(Rc::new(handler));
    }

    /// Choose how headings and body text are aligned. Tags are live objects,
    /// so this restyles the open note instantly without a re-render.
    ///
    /// * headings follow `heading`;
    /// * paragraphs follow `body`;
    /// * lists and quotes stay left-aligned (a centred bullet list reads
    ///   badly) unless `body` is [`gtk::Justification::Fill`];
    /// * code blocks are always left-aligned.
    pub fn set_alignment(&self, heading: gtk::Justification, body: gtk::Justification) {
        let set = |name: &str, j: gtk::Justification| {
            if let Some(tag) = self.tag_table.lookup(name) {
                tag.set_property("justification", j);
            }
        };
        set(names::BODY, body);
        for level in 1..=6u8 {
            set(&names::heading(level), heading);
        }
        let block = if body == gtk::Justification::Fill {
            gtk::Justification::Fill
        } else {
            gtk::Justification::Left
        };
        for depth in 0..names::MAX_LIST_DEPTH {
            set(&names::list(depth), block);
        }
        set(names::BLOCKQUOTE, block);
    }

    /// Re-render this buffer's contents from `source` (raw Markdown).
    /// Parsing (`aletheia_markdown::parse_document`) happens inside this
    /// call so callers never need to depend on `aletheia-markdown`
    /// directly just to show a note.
    ///
    /// Scroll position is preserved across the rebuild below (see
    /// `current_scroll` / restore at the end): `self.buffer.set_text("")`
    /// briefly collapses the view's content to nothing, and GTK clamps the
    /// `ScrolledWindow`'s vertical adjustment down with it. Without
    /// restoring it, anything that re-renders a note already on screen —
    /// most commonly, releasing an inline image's resize grip, which
    /// rewrites the Markdown source and triggers a re-render on the next
    /// autosave — would throw the reader back to the top of the note.
    pub fn render(&self, source: &str) {
        let blocks = aletheia_markdown::parse_document(source);
        let scroll = self.current_scroll();
        self.buffer.set_text("");
        self.link_targets.borrow_mut().clear();
        *self.next_link_id.borrow_mut() = 0;
        // Old widgets were destroyed with their anchors; drop their hooks.
        self.fit_hooks.borrow_mut().clear();
        self.last_avail.set(-1);
        self.table_counter.set(0);
        let mut iter = self.buffer.end_iter();
        let body = get(&self.tag_table, names::BODY);
        self.render_blocks(&blocks, &mut iter, &[body], 0);
        self.restore_scroll(scroll);
    }

    /// Current vertical scroll value of the attached view, if any (see
    /// `render`'s doc comment for why this is saved/restored).
    fn current_scroll(&self) -> Option<(gtk::Adjustment, f64)> {
        let adj = self.view.borrow().as_ref().and_then(|v| v.vadjustment())?;
        let value = adj.value();
        Some((adj, value))
    }

    /// Put the vertical scroll value back. Applied once immediately (covers
    /// the common case where the rebuilt content is already tall enough)
    /// and once more on the next idle pass, after image placeholders and
    /// table widgets have had a chance to claim their layout space, in case
    /// the first restore got clamped to a still-settling, shorter content
    /// height.
    fn restore_scroll(&self, scroll: Option<(gtk::Adjustment, f64)>) {
        let Some((adj, value)) = scroll else { return };
        adj.set_value(value);
        let adj = adj.clone();
        glib::idle_add_local_once(move || adj.set_value(value));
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
                self.insert_block_gap(iter, ctx_tags);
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
                // H1/H2 get a hairline underneath, like HTML/EPUB styles.
                if *level <= 2 {
                    if let Some(view) = self.view.borrow().clone() {
                        self.insert(iter, "\n", ctx_tags);
                        let rule = self.make_rule("al-render-hr-soft");
                        self.insert_widget(&view, &rule, iter);
                    }
                }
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
            Block::CodeBlock { lang, code } => {
                self.render_code_block(lang.as_deref(), code, iter, ctx_tags);
            }
            Block::ThematicBreak => {
                if let Some(view) = self.view.borrow().clone() {
                    let rule = self.make_rule("al-render-hr");
                    self.insert_widget(&view, &rule, iter);
                } else {
                    // Headless fallback.
                    let mut tags = ctx_tags.to_vec();
                    tags.push(get(&self.tag_table, names::MUTED));
                    self.insert(iter, &"─".repeat(48), &tags);
                }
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
        // Per-depth tag = left margin + hanging indent, so wrapped lines
        // line up under the text instead of under the bullet.
        let mut item_ctx = ctx_tags.to_vec();
        item_ctx.push(get(&self.tag_table, &names::list(depth)));
        let mut marker_tags = item_ctx.clone();
        marker_tags.push(marker_tag);

        for (n, item) in items.iter().enumerate() {
            if n > 0 {
                self.insert(iter, "\n", &item_ctx);
            }
            // The tab after the marker lands on the hanging-indent stop.
            let marker = match (kind, item.checked) {
                (_, Some(true)) => "☑\t".to_string(),
                (_, Some(false)) => "☐\t".to_string(),
                (ListKind::Unordered, None) => "•\t".to_string(),
                (ListKind::Ordered { start }, None) => format!("{}.\t", start + n as u64),
            };
            self.insert(iter, &marker, &marker_tags);
            // A nested `List` inside `item.blocks` recurses with depth+1.
            for (bidx, b) in item.blocks.iter().enumerate() {
                if bidx > 0 {
                    self.insert(iter, "\n", &item_ctx);
                }
                self.render_block(b, iter, &item_ctx, depth + 1);
            }
        }
    }

    /// `<pre>`-style block: a full-width tinted panel with a little vertical
    /// padding and, when the fence names a language, a small caption.
    fn render_code_block(
        &self,
        lang: Option<&str>,
        code: &str,
        iter: &mut TextIter,
        ctx_tags: &[TextTag],
    ) {
        let with = |name: &str| {
            let mut t = ctx_tags.to_vec();
            t.push(get(&self.tag_table, name));
            t
        };
        let pad = with(names::CODE_PAD);
        let body = with(names::CODE_BLOCK);
        match lang.map(str::trim).filter(|l| !l.is_empty()) {
            Some(l) => {
                let cap = with(names::CODE_LANG);
                self.insert(iter, &l.to_lowercase(), &cap);
                self.insert(iter, "\n", &cap);
            }
            None => self.insert(iter, "\n", &pad),
        }
        self.insert(iter, code.trim_end_matches('\n'), &body);
        self.insert(iter, "\n", &body);
        // Bottom padding line; the block separator's newline closes it.
        self.insert(iter, "\u{200b}", &pad);
    }

    /// Native table: full visible width, wrapping cells, zebra rows, and
    /// column boundaries the user can drag (double-click one to go back to
    /// automatic widths). Wider-than-screen tables scroll horizontally inside
    /// their own frame instead of widening the whole note.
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

        let cols = rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(header.len());
        if cols == 0 {
            return;
        }

        // Identity of this table across re-renders (position + header text).
        let ordinal = self.table_counter.get();
        self.table_counter.set(ordinal + 1);
        let key = {
            let mut h = DefaultHasher::new();
            ordinal.hash(&mut h);
            cols.hash(&mut h);
            for cell in header {
                plain_text(cell).hash(&mut h);
            }
            h.finish()
        };

        // Content-driven initial proportions.
        let mut max_chars = vec![0usize; cols];
        for (c, cell) in header.iter().enumerate() {
            max_chars[c] = max_chars[c].max(plain_text(cell).chars().count());
        }
        for row in rows {
            for (c, cell) in row.iter().enumerate() {
                max_chars[c] = max_chars[c].max(plain_text(cell).chars().count());
            }
        }
        let weights = layout::column_weights(&max_chars);

        let saved = self
            .col_memory
            .borrow()
            .get(&key)
            .filter(|w| w.len() == cols)
            .cloned();
        let manual = Rc::new(Cell::new(saved.is_some()));
        let widths: Rc<RefCell<Vec<i32>>> =
            Rc::new(RefCell::new(saved.unwrap_or_else(|| {
                layout::fit_widths(&weights, self.current_avail(), MIN_COL_WIDTH)
            })));
        let avail = Rc::new(Cell::new(self.current_avail()));

        // --- cells ---------------------------------------------------------
        let grid = gtk::Grid::new();
        grid.add_css_class("al-render-table");
        grid.set_halign(gtk::Align::Start);
        grid.set_hexpand(false);
        let mut labels: Vec<gtk::Label> = Vec::new(); // row-major
        let last_row = rows.len();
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
                // Wrap anywhere so a long token can never force a column
                // wider than the width we assign it; width-chars 1 keeps the
                // *natural* width tiny so the explicit size request below is
                // the single source of truth for column width.
                label.set_wrap(true);
                label.set_wrap_mode(pango::WrapMode::WordChar);
                label.set_width_chars(1);
                label.set_max_width_chars(1);
                label.set_selectable(true);
                label.set_halign(gtk::Align::Fill);
                label.set_valign(gtk::Align::Fill);
                label.set_hexpand(false);
                label.set_xalign(
                    match alignment.get(col_idx).copied().unwrap_or(Alignment::None) {
                        Alignment::Center => 0.5,
                        Alignment::Right => 1.0,
                        Alignment::None | Alignment::Left => 0.0,
                    },
                );
                label.set_yalign(0.0);
                label.add_css_class("al-tc");
                if row_idx == 0 {
                    label.add_css_class("al-tc-head");
                } else if row_idx % 2 == 0 {
                    label.add_css_class("al-tc-alt");
                }
                if col_idx + 1 == cols {
                    label.add_css_class("al-tc-lastcol");
                }
                if row_idx == last_row {
                    label.add_css_class("al-tc-lastrow");
                }
                grid.attach(&label, col_idx as i32, row_idx as i32, 1, 1);
                labels.push(label);
            }
        }

        // --- draggable column boundaries ----------------------------------
        // Visual + cursor only; the drag itself is handled on the overlay
        // (a stationary widget) because a handle that moves while being
        // dragged would feed its own motion back into the gesture offset.
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&grid));
        overlay.set_halign(gtk::Align::Start);
        let handles: Vec<gtk::Box> = (0..cols)
            .map(|_| {
                let h = gtk::Box::new(gtk::Orientation::Vertical, 0);
                h.add_css_class("al-col-handle");
                h.set_halign(gtk::Align::Start);
                h.set_valign(gtk::Align::Fill);
                h.set_cursor_from_name(Some("col-resize"));
                h.set_tooltip_text(Some("Drag to resize · double-click to auto-fit"));
                overlay.add_overlay(&h);
                h
            })
            .collect();

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .halign(gtk::Align::Start)
            .hexpand(false)
            .child(&overlay)
            .build();
        scroller.add_css_class("al-render-table-scroller");

        // Re-applies `widths` to every cell, handle and the frame.
        let apply: Rc<dyn Fn()> = {
            let (widths, avail, labels, handles, scroller) = (
                widths.clone(),
                avail.clone(),
                labels.clone(),
                handles.clone(),
                scroller.clone(),
            );
            Rc::new(move || {
                let w = widths.borrow();
                for (i, label) in labels.iter().enumerate() {
                    label.set_size_request(w[i % w.len()], -1);
                }
                let mut edge = 0;
                for (i, handle) in handles.iter().enumerate() {
                    edge += w[i];
                    handle.set_margin_start((edge - 5).max(0));
                }
                let total: i32 = w.iter().sum();
                scroller.set_size_request(total.min(avail.get()).max(MIN_COL_WIDTH), -1);
            })
        };
        apply();

        // Follow the visible width while in automatic mode.
        {
            let (widths, manual, avail, apply, weights) = (
                widths.clone(),
                manual.clone(),
                avail.clone(),
                apply.clone(),
                weights.clone(),
            );
            let weak = scroller.downgrade();
            self.fit_hooks.borrow_mut().push(Rc::new(move |a| {
                if weak.upgrade().is_none() {
                    return;
                }
                avail.set(a);
                if !manual.get() {
                    *widths.borrow_mut() = layout::fit_widths(&weights, a, MIN_COL_WIDTH);
                }
                apply();
            }));
        }

        // Drag a boundary to resize that column.
        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target: Rc<Cell<Option<(usize, i32)>>> = Rc::new(Cell::new(None));
        let claimed = Rc::new(Cell::new(false));
        {
            let (widths, target, claimed) = (widths.clone(), target.clone(), claimed.clone());
            drag.connect_drag_begin(move |_, x, _| {
                claimed.set(false);
                let w = widths.borrow();
                target.set(layout::boundary_hit(&w, x, layout::GRAB_TOLERANCE).map(|i| (i, w[i])));
            });
        }
        {
            let (widths, manual, apply, target, claimed) = (
                widths.clone(),
                manual.clone(),
                apply.clone(),
                target.clone(),
                claimed.clone(),
            );
            drag.connect_drag_update(move |g, dx, _| {
                let Some((col, start)) = target.get() else {
                    return;
                };
                // Only take over the pointer once it really is a drag, so
                // plain clicks / double-clicks still reach the handle.
                if !claimed.get() {
                    if dx.abs() < 3.0 {
                        return;
                    }
                    g.set_state(gtk::EventSequenceState::Claimed);
                    claimed.set(true);
                }
                manual.set(true);
                widths.borrow_mut()[col] = layout::dragged_width(start, dx);
                apply();
            });
        }
        {
            let (widths, memory) = (widths.clone(), self.col_memory.clone());
            let claimed = claimed.clone();
            drag.connect_drag_end(move |_, _, _| {
                if claimed.get() {
                    memory.borrow_mut().insert(key, widths.borrow().clone());
                }
            });
        }
        overlay.add_controller(drag);

        // Double-click a handle: back to automatic, window-filling widths.
        for handle in &handles {
            let click = gtk::GestureClick::new();
            let (widths, manual, avail, apply, weights, memory) = (
                widths.clone(),
                manual.clone(),
                avail.clone(),
                apply.clone(),
                weights.clone(),
                self.col_memory.clone(),
            );
            click.connect_pressed(move |_, n_press, _, _| {
                if n_press == 2 {
                    manual.set(false);
                    memory.borrow_mut().remove(&key);
                    *widths.borrow_mut() = layout::fit_widths(&weights, avail.get(), MIN_COL_WIDTH);
                    apply();
                }
            });
            handle.add_controller(click);
        }

        scroller.add_css_class("al-render-table-frame");
        self.insert_widget(&view, &scroller, iter);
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
                alt,
                src,
                width,
                offset_x,
                ..
            } => {
                self.render_image(alt, src, *width, *offset_x, iter, ctx_tags);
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
        offset_x: i32,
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

        // The holder is as wide as the text column, so the picture inside it
        // can be centred (and shifted sideways) by margin alone. The fit hook
        // keeps it in step with the pane width.
        holder.set_halign(gtk::Align::Start);
        holder.set_hexpand(false);
        let avail_cell = Rc::new(Cell::new(self.current_avail()));
        holder.set_size_request(avail_cell.get().max(1), -1);
        let place_slot: PlaceSlot = Rc::default();
        {
            let (weak, avail_cell, place_slot) =
                (holder.downgrade(), avail_cell.clone(), place_slot.clone());
            self.fit_hooks.borrow_mut().push(Rc::new(move |avail| {
                if let Some(holder) = weak.upgrade() {
                    avail_cell.set(avail);
                    holder.set_size_request(avail.max(1), -1);
                    let place = place_slot.borrow().clone();
                    if let Some(place) = place {
                        place();
                    }
                }
            }));
        }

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
        let (avail_for_load, place_slot_for_load) = (avail_cell.clone(), place_slot.clone());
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
                        let (overlay, place) = build_resizable_picture(
                            &holder_for_load,
                            avail_for_load,
                            texture,
                            display_width,
                            display_height,
                            offset_x,
                            alt_text,
                            src_text,
                            resize_handler,
                        );
                        holder_for_load.remove(&loading_for_load);
                        holder_for_load.append(&overlay);
                        place();
                        *place_slot_for_load.borrow_mut() = Some(place);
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

    /// Separator between two blocks: the first `\n` ends the previous
    /// paragraph, the second is an *empty paragraph in a tiny font* — a
    /// CSS-like paragraph margin instead of a whole blank line.
    fn insert_block_gap(&self, iter: &mut TextIter, ctx_tags: &[TextTag]) {
        self.insert(iter, "\n", ctx_tags);
        let mut gap = ctx_tags.to_vec();
        gap.push(get(&self.tag_table, names::GAP));
        self.insert(iter, "\n", &gap);
    }

    /// Anchor `widget` in the buffer at `iter` (its own paragraph).
    fn insert_widget(
        &self,
        view: &gtk::TextView,
        widget: &impl IsA<gtk::Widget>,
        iter: &mut TextIter,
    ) {
        let anchor = self.buffer.create_child_anchor(iter);
        view.add_child_at_anchor(widget, &anchor);
        *iter = self.buffer.end_iter();
    }

    /// A horizontal rule that always spans the full visible width.
    fn make_rule(&self, css_class: &str) -> gtk::Separator {
        let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
        rule.add_css_class(css_class);
        rule.set_hexpand(false);
        rule.set_halign(gtk::Align::Start);
        rule.set_size_request(self.current_avail(), -1);
        let weak = rule.downgrade();
        self.fit_hooks.borrow_mut().push(Rc::new(move |avail| {
            if let Some(rule) = weak.upgrade() {
                rule.set_size_request(avail, -1);
            }
        }));
        rule
    }
}

/// Builds the picture + its resize grip. Returns the overlay and a `place`
/// closure that (re)positions it inside `holder` (centred, plus the user's
/// horizontal shift).
///
/// Interaction (all gestures live on the stationary `holder`, because the
/// overlay itself moves/grows while dragging and would corrupt the offsets):
/// * drag the corner grip → resize (centre stays put, so the grip follows the
///   pointer);
/// * drag anywhere else on the image → shift it left/right (horizontal only).
///
/// Nothing is written while dragging: the live size/offset are plain local
/// values, and the handler runs once, on release.
#[allow(clippy::too_many_arguments)]
fn build_resizable_picture(
    holder: &gtk::Box,
    avail: Rc<Cell<i32>>,
    texture: gdk::Texture,
    initial_width: i32,
    initial_height: i32,
    initial_offset: i32,
    alt: String,
    src: String,
    resize_handler: Option<ImageResizeHandler>,
) -> (gtk::Overlay, Rc<dyn Fn()>) {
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
    overlay.set_halign(gtk::Align::Start);
    overlay.set_valign(gtk::Align::Start);
    overlay.set_cursor_from_name(Some("grab"));

    // A label (not a button) so no click gesture competes with the drag.
    let handle = gtk::Label::new(Some("↘"));
    handle.set_can_target(true);
    handle.add_css_class("al-image-resize-handle");
    handle.set_tooltip_text(Some("Drag to resize"));
    handle.set_halign(gtk::Align::End);
    handle.set_valign(gtk::Align::End);
    handle.set_cursor_from_name(Some("nwse-resize"));
    overlay.add_overlay(&handle);

    // Live (uncommitted) state.
    let offset = Rc::new(Cell::new(initial_offset));
    let aspect = initial_height as f64 / initial_width.max(1) as f64;

    let place: Rc<dyn Fn()> = {
        let (overlay, picture, offset, avail) = (
            overlay.clone(),
            picture.clone(),
            offset.clone(),
            avail.clone(),
        );
        Rc::new(move || {
            let w = picture.width_request().max(1);
            let a = avail.get();
            let left = if a <= 0 {
                0
            } else {
                (a / 2 + offset.get() - w / 2).clamp(0, (a - w).max(0))
            };
            overlay.set_margin_start(left);
        })
    };

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        None,
        Resize,
        Shift,
    }
    let mode = Rc::new(Cell::new(Mode::None));
    // (width, offset) at the moment the drag began.
    let origin = Rc::new(Cell::new((initial_width, initial_offset)));
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    {
        let (mode, origin, picture, offset) = (
            mode.clone(),
            origin.clone(),
            picture.clone(),
            offset.clone(),
        );
        let (handle, overlay, holder) = (handle.clone(), overlay.clone(), holder.clone());
        drag.connect_drag_begin(move |gesture, x, y| {
            let at = gtk::graphene::Point::new(x as f32, y as f32);
            let hit = |w: &gtk::Widget| {
                w.compute_bounds(&holder)
                    .map(|r| r.contains_point(&at))
                    .unwrap_or(false)
            };
            let m = if hit(handle.upcast_ref()) {
                Mode::Resize
            } else if hit(overlay.upcast_ref()) {
                Mode::Shift
            } else {
                Mode::None
            };
            mode.set(m);
            if m == Mode::None {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            origin.set((picture.width_request().max(1), offset.get()));
        });
    }
    {
        let (mode, origin, picture, offset, place, avail) = (
            mode.clone(),
            origin.clone(),
            picture.clone(),
            offset.clone(),
            place.clone(),
            avail.clone(),
        );
        drag.connect_drag_update(move |_, dx, _| {
            let (w0, o0) = origin.get();
            match mode.get() {
                Mode::Resize => {
                    // Centre fixed, so the right edge (and the grip) follows
                    // the pointer: width changes by twice the drag distance.
                    let cap = avail.get().clamp(64, 2400);
                    let width = ((w0 as f64 + 2.0 * dx).round() as i32).clamp(64, cap);
                    let height = ((width as f64 * aspect).round() as i32).max(1);
                    picture.set_size_request(width, height);
                    place();
                }
                Mode::Shift => {
                    let half = (avail.get() / 2).max(0);
                    offset.set(((o0 as f64 + dx).round() as i32).clamp(-half, half));
                    place();
                }
                Mode::None => {}
            }
        });
    }
    {
        let (mode, picture, offset) = (mode.clone(), picture.clone(), offset.clone());
        drag.connect_drag_end(move |_, _, _| {
            if mode.replace(Mode::None) == Mode::None {
                return;
            }
            let width = picture.width_request().max(64) as u32;
            let x = offset.get();
            if let Some(handler) = resize_handler.clone() {
                let (src, alt) = (src.clone(), alt.clone());
                // Saving rewrites the note and re-renders the preview, which
                // destroys this widget and this gesture; never do that from
                // inside the gesture's own signal.
                glib::idle_add_local_once(move || handler(src, alt, width, x));
            }
        });
    }
    holder.add_controller(drag);
    (overlay, place)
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
            Inline::Link { text, href, .. } => {
                // A real <a>: GtkLabel opens it with the default handler.
                let _ = write!(
                    out,
                    "<a href=\"{}\">{}</a>",
                    glib::markup_escape_text(href),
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

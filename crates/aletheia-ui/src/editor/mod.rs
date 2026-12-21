//! [`EditorPane`] — the right-hand column: breadcrumb, tags and title, the
//! View-Mode-toggleable body (raw Markdown source while editing, rendered
//! preview via `aletheia-render-gtk` otherwise), and the bottom formatting
//! toolbar.
//!
//! Highlights:
//! * debounced autosave (see [`AUTOSAVE_DEBOUNCE_MS`]);
//! * pin / favourite / tag / info controls above the title;
//! * `Enter` inside a list continues it (`- `, `1. `, `- [ ] `); `Enter` on
//!   an empty item ends the list;
//! * keyboard shortcuts for common formatting and editing actions;
//! * current-note find with highlighted matches in source and preview;
//! * links in the rendered view are clickable.

mod format;
pub(crate) mod mdkeys;
mod toolbar;
pub use toolbar::{Action, Toolbar};

use crate::config::TextAlign;
use crate::state::{SharedState, ViewMode};
use crate::widgets::{
    add_search_tags, danger_menu_item, menu_heading, menu_item, FindBar, IconButton,
};
use aletheia_core::{NoteId, TagId};
use aletheia_icons::IconName;
use aletheia_render_gtk::MarkdownBuffer;
use format::{heading_level, inside_delimited, parse_list_prefix};
use gio::prelude::*;
use gtk::prelude::*;
use gtk::{
    Align, Box as GtkBox, Entry, Label, Orientation, ScrolledWindow, Stack, TextBuffer, TextView,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How long to wait after the last keystroke before persisting to
/// `aletheia-storage` and re-indexing for search.
const AUTOSAVE_DEBOUNCE_MS: u32 = 400;

/// Horizontal gutter of the editor pane (header, source and preview).
const SIDE_MARGIN: i32 = 28;

type NoteIdHandler = Box<dyn Fn(NoteId)>;

struct Inner {
    state: SharedState,
    widget: GtkBox,
    breadcrumb: Label,
    title_entry: Entry,
    view_mode_label: Label,
    pin_btn: IconButton,
    star_btn: IconButton,
    tags_row: GtkBox,
    tag_popover: gtk::Popover,
    info_popover: gtk::Popover,
    stack: Stack,
    source_view: TextView,
    source_buffer: TextBuffer,
    preview_view: TextView,
    preview: MarkdownBuffer,
    toolbar: Toolbar,
    toolbar_scroller: ScrolledWindow,
    find_bar: FindBar,
    source_search_tag: gtk::TextTag,
    source_active_search_tag: gtk::TextTag,
    preview_search_tag: gtk::TextTag,
    preview_active_search_tag: gtk::TextTag,
    /// The next preview render is for a *different note* (start at the top,
    /// don't inherit the previous note's scroll position).
    fresh_preview: Cell<bool>,
    /// Text position (0..1) last handed to the preview as "show this", so a
    /// round trip Edit → View → Edit doesn't nudge the caret.
    last_view_hint: Cell<Option<f64>>,
    /// Set when the reader scrolled / navigated the preview themselves
    /// (wheel, keys, scrollbar or mouse drag) since it was last shown. Only
    /// then does going back to the source move the caret; otherwise the
    /// caret and scroll position stay exactly where they were.
    preview_moved: Rc<Cell<bool>>,
    /// `(pane width, content width)` last applied by `fit_column`.
    col_state: Cell<(i32, i32)>,
    current_note: RefCell<Option<NoteId>>,
    autosave_source: RefCell<Option<glib::SourceId>>,
    /// Guards against the programmatic `source_buffer.set_text(...)` done
    /// by `load_note` re-triggering the "changed" handler (which would
    /// otherwise schedule an autosave of a note onto itself and stomp
    /// `updated_at` just from switching notes).
    suppress_change_handler: Cell<bool>,
    on_saved: RefCell<Option<Box<dyn Fn()>>>,
    on_changed: RefCell<Option<Box<dyn Fn()>>>,
    on_delete: RefCell<Option<NoteIdHandler>>,
    on_search: RefCell<Option<Box<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct EditorPane {
    inner: Rc<Inner>,
}

fn header_icon(icon: IconName) -> IconButton {
    let btn = IconButton::with_size(icon, 15);
    btn.set_css_classes(&["al-titlebar-icon-button"]);
    btn
}

fn popover_for(parent: &gtk::Button) -> gtk::Popover {
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    popover.add_css_class("al-context-menu");
    popover.set_parent(parent);
    let p = popover.clone();
    parent.connect_destroy(move |_| p.unparent());
    popover
}

impl EditorPane {
    pub fn new(state: &SharedState) -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 0);
        widget.add_css_class("al-editor-pane");
        widget.set_hexpand(true);

        // --- header: breadcrumb, view-mode + icon row ---------------------
        let header = GtkBox::new(Orientation::Vertical, 4);
        header.set_margin_top(12);
        header.set_margin_start(SIDE_MARGIN);
        header.set_margin_end(SIDE_MARGIN - 8);

        let top_row = GtkBox::new(Orientation::Horizontal, 4);
        let breadcrumb = Label::builder()
            .label("")
            .halign(Align::Start)
            .hexpand(true)
            .css_classes(["al-editor-breadcrumb"])
            .build();
        breadcrumb.set_ellipsize(pango::EllipsizeMode::End);
        top_row.append(&breadcrumb);

        let view_mode_label = Label::new(Some("Edit"));
        let view_mode_pill = gtk::Button::builder()
            .css_classes(["al-view-mode-pill"])
            .child(&view_mode_label)
            .tooltip_text("Switch between editing and reading (Ctrl+E)")
            .build();
        top_row.append(&view_mode_pill);

        let search_btn = header_icon(IconName::Search);
        search_btn.set_tooltip("Find in this note (Ctrl+F)");
        let tag_btn = header_icon(IconName::Tag);
        tag_btn.set_tooltip("Add a tag");
        let pin_btn = header_icon(IconName::Pin);
        pin_btn.set_tooltip("Pin to top");
        let star_btn = header_icon(IconName::Star);
        star_btn.set_tooltip("Add to favorites");
        let info_btn = header_icon(IconName::Info);
        info_btn.set_tooltip("Note details");
        let full_btn = header_icon(IconName::Fullscreen);
        full_btn.set_tooltip("Toggle fullscreen (F11)");
        for b in [
            &search_btn,
            &tag_btn,
            &pin_btn,
            &star_btn,
            &info_btn,
            &full_btn,
        ] {
            top_row.append(&b.widget);
        }
        header.append(&top_row);

        let title_entry = Entry::builder()
            .placeholder_text("Untitled")
            .css_classes(["al-editor-title-entry"])
            .has_frame(false)
            .build();
        header.append(&title_entry);

        // Tag chips (rebuilt whenever the note or its tags change).
        let tags_row = GtkBox::new(Orientation::Horizontal, 6);
        tags_row.add_css_class("al-tags-row");
        header.append(&tags_row);
        widget.append(&header);

        // Find / replace inside the currently open note (self-contained
        // widget; `set_target` below points it at whichever pane is shown).
        let find_bar = FindBar::new();
        widget.append(find_bar.widget());

        let sep = gtk::Separator::new(Orientation::Horizontal);
        sep.add_css_class("al-header-rule");
        widget.append(&sep);

        // --- body: stack of [source] / [preview] / [empty state] ----------
        let source_buffer = TextBuffer::new(None);
        source_buffer.set_enable_undo(true);
        let (source_search_tag, source_active_search_tag) =
            add_search_tags(&source_buffer, "al-source-find");
        let source_view = TextView::builder()
            .buffer(&source_buffer)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(20)
            .bottom_margin(32)
            .left_margin(SIDE_MARGIN)
            .right_margin(SIDE_MARGIN)
            .pixels_below_lines(2)
            .css_classes(["al-editor-textview", "al-editor-source"])
            .build();
        let source_scroller = ScrolledWindow::builder()
            .vexpand(true)
            .child(&source_view)
            .build();

        // Obsidian Warm pass: the active palette (`UiConfig::theme_name`,
        // default "Obsidian Warm" — see `crate::style::apply_editor_theme`)
        // now drives every markdown-preview color, not just the accent, so
        // this reads the resolved `Theme` from `crate::style` instead of
        // recoloring `Theme::dark()` with just `accent_panel3`.
        let preview = MarkdownBuffer::new(crate::style::current_theme());
        let (preview_search_tag, preview_active_search_tag) =
            add_search_tags(preview.buffer(), "al-preview-find");
        let preview_view = TextView::builder()
            .buffer(preview.buffer())
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(20)
            .bottom_margin(32)
            .left_margin(SIDE_MARGIN)
            .right_margin(SIDE_MARGIN)
            .pixels_below_lines(4)
            .css_classes(["al-editor-textview", "al-editor-preview"])
            .build();
        let preview_scroller = ScrolledWindow::builder()
            .vexpand(true)
            .child(&preview_view)
            .build();

        let preview_moved = Rc::new(Cell::new(false));
        {
            let flag = preview_moved.clone();
            let wheel = gtk::EventControllerScroll::new(
                gtk::EventControllerScrollFlags::VERTICAL
                    | gtk::EventControllerScrollFlags::KINETIC,
            );
            wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
            wheel.connect_scroll(move |_, _, _| {
                flag.set(true);
                glib::Propagation::Proceed
            });
            preview_scroller.add_controller(wheel);

            let flag = preview_moved.clone();
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            keys.connect_key_pressed(move |_, key, _, _| {
                if matches!(
                    key,
                    gdk::Key::Page_Up
                        | gdk::Key::Page_Down
                        | gdk::Key::Home
                        | gdk::Key::End
                        | gdk::Key::Up
                        | gdk::Key::Down
                        | gdk::Key::space
                ) {
                    flag.set(true);
                }
                glib::Propagation::Proceed
            });
            preview_scroller.add_controller(keys);

            // Scrollbar drags / click-drag in the text.
            let flag = preview_moved.clone();
            let drag = gtk::GestureDrag::new();
            drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            drag.connect_drag_update(move |_, _, dy| {
                if dy.abs() > 2.0 {
                    flag.set(true);
                }
            });
            preview_scroller.add_controller(drag);
        }

        let empty = GtkBox::new(Orientation::Vertical, 6);
        empty.set_valign(Align::Center);
        empty.set_halign(Align::Center);
        empty.append(
            &Label::builder()
                .label("No note open")
                .css_classes(["al-empty-title"])
                .build(),
        );
        empty.append(
            &Label::builder()
                .label("Pick a note from the list, or press Ctrl+N to write a new one.")
                .css_classes(["al-empty-hint"])
                .build(),
        );

        let stack = Stack::new();
        stack.add_named(&source_scroller, Some("source"));
        stack.add_named(&preview_scroller, Some("preview"));
        stack.add_named(&empty, Some("empty"));
        stack.set_visible_child_name("source");
        widget.append(&stack);

        // --- bottom toolbar (scrolls sideways on narrow windows) -------------
        let toolbar = Toolbar::new();
        // Centre the formatting groups when there is room (it still scrolls
        // sideways on a narrow pane).
        toolbar.widget.set_halign(Align::Center);
        let toolbar_scroller = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&toolbar.widget)
            .build();
        toolbar_scroller.add_css_class("al-editor-toolbar-scroller");
        widget.append(&toolbar_scroller);

        let tag_popover = popover_for(&tag_btn.widget);
        let info_popover = popover_for(&info_btn.widget);

        let this = Self {
            inner: Rc::new(Inner {
                state: state.clone(),
                widget,
                breadcrumb,
                title_entry,
                view_mode_label,
                pin_btn: pin_btn.clone(),
                star_btn: star_btn.clone(),
                tags_row,
                tag_popover,
                info_popover,
                stack,
                source_view,
                source_buffer,
                preview_view,
                preview,
                toolbar,
                toolbar_scroller,
                find_bar,
                source_search_tag,
                source_active_search_tag,
                preview_search_tag,
                preview_active_search_tag,
                fresh_preview: Cell::new(false),
                last_view_hint: Cell::new(None),
                preview_moved,
                col_state: Cell::new((-1, -1)),
                current_note: RefCell::new(None),
                autosave_source: RefCell::new(None),
                suppress_change_handler: Cell::new(false),
                on_saved: RefCell::new(None),
                on_changed: RefCell::new(None),
                on_delete: RefCell::new(None),
                on_search: RefCell::new(None),
            }),
        };

        // The renderer needs the concrete TextView to attach table/image
        // widgets to GtkTextBuffer child anchors.
        this.inner.preview.set_view(&this.inner.preview_view);
        // Double-click a table cell in the reading view to edit it; the text
        // is written back into the note's Markdown source.
        {
            let weak = Rc::downgrade(&this.inner);
            let can_edit: Rc<dyn Fn() -> bool> = {
                let weak = weak.clone();
                Rc::new(move || {
                    weak.upgrade()
                        .is_some_and(|i| i.current_note.borrow().is_some())
                })
            };
            let rerender: Rc<dyn Fn(&str)> = Rc::new(move |text: &str| {
                if let Some(i) = weak.upgrade() {
                    i.preview.render(text);
                }
            });
            crate::tableedit::enable(
                &this.inner.preview,
                this.inner.source_buffer.clone(),
                can_edit,
                rerender,
            );
        }
        // Keep this as a weak reference: the renderer is owned by `Inner`,
        // so capturing `EditorPane` strongly here would form an Rc cycle.
        let resize_editor = Rc::downgrade(&this.inner);
        this.inner
            .preview
            .set_image_resize_handler(move |src, alt, width, offset| {
                if let Some(inner) = resize_editor.upgrade() {
                    EditorPane { inner }.persist_image_attrs(&src, &alt, width, offset);
                }
            });

        this.wire_view_mode_toggle(&view_mode_pill);
        this.wire_autosave(state);
        this.wire_title_entry(state);
        this.wire_toolbar();
        this.wire_keys();
        this.wire_render_complete();
        this.wire_preview_links();
        this.wire_toolbar_state();
        this.wire_mode_context_menu();
        this.wire_header_buttons(
            &search_btn,
            &tag_btn,
            &pin_btn,
            &star_btn,
            &info_btn,
            &full_btn,
        );

        // Alignment + reading column from the saved settings, and keep the
        // column centred as the pane is resized (window, pane drag, collapse).
        let ui_now = state.ui.borrow().clone();
        this.apply_appearance(&ui_now);
        {
            let weak = Rc::downgrade(&this.inner);
            this.inner
                .widget
                .add_tick_callback(move |w, _| match weak.upgrade() {
                    Some(inner) => {
                        EditorPane { inner }.fit_column(w.width());
                        glib::ControlFlow::Continue
                    }
                    None => glib::ControlFlow::Break,
                });
        }

        // Make the stack / pill / toolbar agree with the initial mode.
        let initial_mode = *state.view_mode.borrow();
        this.apply_view_mode(initial_mode, state);

        this
    }

    pub fn widget(&self) -> &GtkBox {
        &self.inner.widget
    }

    /// Apply the alignment settings (headings, body text, note title) and
    /// refresh the reading column. Called at start-up and whenever the
    /// settings window changes one of them.
    pub fn apply_appearance(&self, ui: &crate::config::UiConfig) {
        let inner = &self.inner;
        inner.preview.set_alignment(
            ui.heading_align.justification(),
            ui.text_align.justification(),
        );
        // The title and tag chips follow the heading alignment.
        let heading = match ui.heading_align {
            TextAlign::Justify => TextAlign::Left,
            a => a,
        };
        gtk::prelude::EntryExt::set_alignment(&inner.title_entry, heading.xalign());
        inner.tags_row.set_halign(heading.halign());
        // Force `fit_column` to recompute even if the width did not change.
        inner.col_state.set((-1, -1));
        self.fit_column(inner.widget.width());
    }

    /// Centre the title, tags and both text views in a column of at most
    /// `content_width` px. Margins are only touched when the pane width or
    /// the setting actually changes, so this is cheap to call every frame.
    fn fit_column(&self, pane_width: i32) {
        let inner = &self.inner;
        let Ok(ui) = inner.state.ui.try_borrow() else {
            return;
        };
        let content = ui.content_width;
        drop(ui);
        if pane_width <= 0 || inner.col_state.get() == (pane_width, content) {
            return;
        }
        inner.col_state.set((pane_width, content));
        // Space on each side of the column, beyond the normal gutter.
        let extra = if content <= 0 {
            0
        } else {
            ((pane_width - content) / 2 - SIDE_MARGIN).max(0)
        };
        inner.title_entry.set_margin_start(extra);
        // The header's end gutter is 8px narrower than the text views' (so the
        // icon buttons' padding lines up); make it up here.
        inner.title_entry.set_margin_end(extra + 8);
        inner.tags_row.set_margin_start(extra);
        inner.tags_row.set_margin_end(extra + 8);
        let side = SIDE_MARGIN + extra;
        for view in [&inner.source_view, &inner.preview_view] {
            view.set_left_margin(side);
            view.set_right_margin(side);
        }
    }

    // --- callbacks to the window ---------------------------------------

    /// Fired after the title/body was persisted, so the note list can
    /// refresh that row (title / time).
    pub fn connect_saved(&self, f: impl Fn() + 'static) {
        *self.inner.on_saved.borrow_mut() = Some(Box::new(f));
    }

    /// Fired after pin / favourite / tags changed.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        *self.inner.on_changed.borrow_mut() = Some(Box::new(f));
    }

    /// Fired when "Delete note…" is chosen in the details popover.
    pub fn connect_delete_requested(&self, f: impl Fn(NoteId) + 'static) {
        *self.inner.on_delete.borrow_mut() = Some(Box::new(f));
    }

    /// Fired when the editor header's magnifier is clicked.
    pub fn connect_search_requested(&self, f: impl Fn() + 'static) {
        *self.inner.on_search.borrow_mut() = Some(Box::new(f));
    }

    /// Open the current-note find bar and focus its query field.
    pub fn focus_note_search(&self) {
        if self.inner.current_note.borrow().is_none() {
            return;
        }
        self.inner.find_bar.open(false);
    }

    /// Open find with the replace row showing (Ctrl+H).
    pub fn focus_note_replace(&self) {
        if self.inner.current_note.borrow().is_none() {
            return;
        }
        self.inner.find_bar.open(true);
    }

    /// The preview fills in progressively; once the last block is in, search
    /// results (which only see rendered text) must be recomputed.
    fn wire_render_complete(&self) {
        let weak = Rc::downgrade(&self.inner);
        self.inner.preview.connect_render_complete(move || {
            if let Some(inner) = weak.upgrade() {
                if *inner.state.view_mode.borrow() == ViewMode::Preview {
                    inner.find_bar.refresh_if_open();
                }
            }
        });
    }

    fn notify_saved(&self) {
        if let Some(f) = self.inner.on_saved.borrow().as_ref() {
            f();
        }
    }

    fn notify_changed(&self) {
        if let Some(f) = self.inner.on_changed.borrow().as_ref() {
            f();
        }
    }

    // --- loading notes -------------------------------------------------

    /// Open an **existing** note. Existing notes always open in view
    /// (rendered preview) mode; press the pill in the header to edit.
    pub fn load_note(&self, note_id: NoteId, state: &SharedState) {
        self.load_note_in_mode(note_id, state, ViewMode::Preview);
    }

    /// Open a **just-created** note. New notes always open in edit mode,
    /// with the title selected so you can start typing right away.
    pub fn load_new_note(&self, note_id: NoteId, state: &SharedState) {
        self.load_note_in_mode(note_id, state, ViewMode::Source);
        self.inner.title_entry.grab_focus();
        self.inner.title_entry.select_region(0, -1);
    }

    /// Nothing is open (e.g. the open note was just deleted).
    pub fn show_empty(&self, state: &SharedState) {
        self.show_empty_inner(state);
    }

    fn show_empty_inner(&self, state: &SharedState) {
        self.inner.find_bar.close();
        // Cancel — never flush — a pending autosave: the note is gone.
        if let Some(src) = self.inner.autosave_source.borrow_mut().take() {
            src.remove();
        }
        *self.inner.current_note.borrow_mut() = None;
        *state.selected_note.borrow_mut() = None;
        self.inner.suppress_change_handler.set(true);
        self.inner.title_entry.set_text("");
        self.inner.source_buffer.set_text("");
        self.inner.suppress_change_handler.set(false);
        self.inner.breadcrumb.set_label("");
        self.inner.title_entry.set_sensitive(false);
        self.inner.toolbar_scroller.set_sensitive(false);
        self.inner.stack.set_visible_child_name("empty");
        self.clear_tag_chips();
        self.inner.pin_btn.set_toggled(false);
        self.inner.star_btn.set_toggled(false);
        self.inner.view_mode_label.set_label("Edit");
    }

    // --- loading ---------------------------------------------------------

    fn load_note_in_mode(&self, note_id: NoteId, state: &SharedState, mode: ViewMode) {
        self.flush_pending_autosave(state);

        {
            let ws = state.workspace.borrow();
            let Ok(note) = ws.note(note_id) else {
                log::warn!("load_note: note {note_id} not found");
                return;
            };

            *self.inner.current_note.borrow_mut() = Some(note_id);
            *state.selected_note.borrow_mut() = Some(note_id);
            // Remember this as the note to reopen on next launch (see
            // `AppState::new` / `AppState::note_opened`).
            state.note_opened(note_id);

            self.inner.suppress_change_handler.set(true);
            self.inner.title_entry.set_text(&note.title);
            // Loading a note must not be undoable (Ctrl+Z would otherwise
            // wipe the freshly opened note), and the previous note's undo
            // history must not leak into this one.
            let buf = &self.inner.source_buffer;
            buf.begin_irreversible_action();
            buf.set_text(&note.body);
            buf.end_irreversible_action();
            buf.place_cursor(&buf.start_iter());
            self.inner.suppress_change_handler.set(false);
            // Different note: the preview starts from the top, and an open
            // find bar re-searches the new text instead of going stale.
            self.inner.fresh_preview.set(true);
            self.inner.last_view_hint.set(None);
            self.inner.find_bar.refresh_if_open();

            let breadcrumb_text = match note.notebook_id {
                Some(nb_id) => {
                    let mut chain: Vec<String> = ws
                        .ancestors(nb_id)
                        .iter()
                        .rev()
                        .map(|n| n.name.clone())
                        .collect();
                    if let Ok(nb) = ws.notebook(nb_id) {
                        chain.push(nb.name.clone());
                    }
                    chain.join("  /  ")
                }
                None => "Unfiled".to_string(),
            };
            self.inner.breadcrumb.set_label(&breadcrumb_text);
        }

        self.inner.title_entry.set_sensitive(true);
        self.inner.toolbar_scroller.set_sensitive(true);
        *state.view_mode.borrow_mut() = mode;
        self.apply_view_mode(mode, state);
        self.refresh_header(state);
    }

    /// Re-read pin / favourite / tags / breadcrumb from the workspace
    /// (after they were changed from outside the editor, e.g. the note
    /// list's context menu).
    pub fn refresh_header(&self, state: &SharedState) {
        let Some(id) = *self.inner.current_note.borrow() else {
            return;
        };
        let (pinned, favorite, tags, notebook) = {
            let ws = state.workspace.borrow();
            let Ok(n) = ws.note(id) else { return };
            let tags: Vec<(TagId, String)> = n
                .tags
                .iter()
                .filter_map(|t| ws.tag(*t).ok().map(|t| (t.id, t.name.clone())))
                .collect();
            let nb = match n.notebook_id {
                Some(nb_id) => {
                    let mut chain: Vec<String> = ws
                        .ancestors(nb_id)
                        .iter()
                        .rev()
                        .map(|x| x.name.clone())
                        .collect();
                    if let Ok(nb) = ws.notebook(nb_id) {
                        chain.push(nb.name.clone());
                    }
                    chain.join("  /  ")
                }
                None => "Unfiled".to_string(),
            };
            (n.pinned, n.favorite, tags, nb)
        };
        self.inner.breadcrumb.set_label(&notebook);
        self.inner.pin_btn.set_toggled(pinned);
        self.inner
            .pin_btn
            .set_tooltip(if pinned { "Unpin" } else { "Pin to top" });
        self.inner.star_btn.set_toggled(favorite);
        self.inner.star_btn.set_tooltip(if favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        });
        self.rebuild_tag_chips(id, &tags);
    }

    fn clear_tag_chips(&self) {
        while let Some(child) = self.inner.tags_row.first_child() {
            self.inner.tags_row.remove(&child);
        }
    }

    fn rebuild_tag_chips(&self, note_id: NoteId, tags: &[(TagId, String)]) {
        self.clear_tag_chips();
        for (tag_id, name) in tags {
            let tag_id = *tag_id;
            let label = Label::new(Some(&format!("#{name}  ×")));
            let chip = gtk::Button::builder()
                .child(&label)
                .css_classes(["flat", "al-tag-chip"])
                .tooltip_text("Click to remove this tag")
                .build();
            let this = self.clone();
            chip.connect_clicked(move |_| {
                let this = this.clone();
                // The chip is destroyed by the refresh, so defer it.
                glib::idle_add_local_once(move || {
                    this.inner.state.remove_tag_from_note(note_id, tag_id);
                    this.refresh_header(&this.inner.state);
                    this.notify_changed();
                });
            });
            self.inner.tags_row.append(&chip);
        }
        let add = gtk::Button::builder()
            .label("+ Tag")
            .css_classes(["flat", "al-tag-add"])
            .tooltip_text("Add a tag")
            .build();
        let this = self.clone();
        add.connect_clicked(move |_| this.open_tag_popover());
        self.inner.tags_row.append(&add);
    }

    // --- header buttons ---------------------------------------------------

    fn wire_header_buttons(
        &self,
        search: &IconButton,
        tag: &IconButton,
        pin: &IconButton,
        star: &IconButton,
        info: &IconButton,
        full: &IconButton,
    ) {
        {
            let this = self.clone();
            search.connect_clicked(move |_| {
                if let Some(f) = this.inner.on_search.borrow().as_ref() {
                    f();
                }
            });
        }
        {
            let this = self.clone();
            tag.connect_clicked(move |_| this.open_tag_popover());
        }
        {
            let this = self.clone();
            pin.connect_clicked(move |_| {
                if let Some(id) = *this.inner.current_note.borrow() {
                    this.inner.state.toggle_pinned(id);
                    this.refresh_header(&this.inner.state);
                    this.notify_changed();
                }
            });
        }
        {
            let this = self.clone();
            star.connect_clicked(move |_| {
                if let Some(id) = *this.inner.current_note.borrow() {
                    this.inner.state.toggle_favorite(id);
                    this.refresh_header(&this.inner.state);
                    this.notify_changed();
                }
            });
        }
        {
            let this = self.clone();
            info.connect_clicked(move |_| this.open_info_popover());
        }
        {
            let this = self.clone();
            full.connect_clicked(move |_| {
                if let Some(win) = this
                    .inner
                    .widget
                    .root()
                    .and_then(|r| r.downcast::<gtk::Window>().ok())
                {
                    if win.is_fullscreen() {
                        win.unfullscreen();
                    } else {
                        win.fullscreen();
                    }
                }
            });
        }
    }

    /// Popover under the tag icon: a text field (Enter adds the tag) and
    /// one-click suggestions from the tags that already exist.
    fn open_tag_popover(&self) {
        let Some(note_id) = *self.inner.current_note.borrow() else {
            return;
        };
        let state = self.inner.state.clone();
        let popover = self.inner.tag_popover.clone();

        let content = GtkBox::new(Orientation::Vertical, 6);
        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.set_margin_start(8);
        content.set_margin_end(8);
        content.set_size_request(220, -1);

        let entry = Entry::builder()
            .placeholder_text("New tag, then Enter")
            .css_classes(["al-search-entry"])
            .build();
        content.append(&entry);

        let suggestions: Vec<String> = {
            let ws = state.workspace.borrow();
            let have: Vec<TagId> = ws
                .note(note_id)
                .map(|n| n.tags.iter().copied().collect())
                .unwrap_or_default();
            let mut v: Vec<String> = ws
                .all_tags()
                .filter(|t| !have.contains(&t.id))
                .map(|t| t.name.clone())
                .collect();
            v.sort_by_key(|n| n.to_lowercase());
            v
        };

        let add_tag = {
            let this = self.clone();
            let popover = popover.clone();
            move |name: &str| {
                popover.popdown();
                if this.inner.state.add_tag_to_note(note_id, name).is_some() {
                    this.refresh_header(&this.inner.state);
                    this.notify_changed();
                }
            }
        };

        if !suggestions.is_empty() {
            content.append(&menu_heading("EXISTING TAGS"));
            let list = GtkBox::new(Orientation::Vertical, 0);
            for name in suggestions {
                let item = menu_item(&format!("#{name}"));
                let add_tag = add_tag.clone();
                item.connect_clicked(move |_| add_tag(&name));
                list.append(&item);
            }
            let scroller = ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height(160)
                .child(&list)
                .build();
            content.append(&scroller);
        }

        {
            let add_tag = add_tag.clone();
            entry.connect_activate(move |e| add_tag(e.text().as_str()));
        }

        popover.set_child(Some(&content));
        popover.popup();
        entry.grab_focus();
    }

    /// Popover under the (i) icon: dates, size and the delete action.
    fn open_info_popover(&self) {
        let Some(note_id) = *self.inner.current_note.borrow() else {
            return;
        };
        let state = self.inner.state.clone();
        let popover = self.inner.info_popover.clone();

        // Use what is on screen for the size so unsaved typing counts.
        let buf = &self.inner.source_buffer;
        let body = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let words = body.split_whitespace().count();
        let chars = body.chars().count();
        let (created, updated) = {
            let ws = state.workspace.borrow();
            match ws.note(note_id) {
                Ok(n) => (
                    n.created_at
                        .with_timezone(&chrono::Local)
                        .format("%b %-d, %Y  %H:%M")
                        .to_string(),
                    n.updated_at
                        .with_timezone(&chrono::Local)
                        .format("%b %-d, %Y  %H:%M")
                        .to_string(),
                ),
                Err(_) => return,
            }
        };

        let content = GtkBox::new(Orientation::Vertical, 2);
        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.set_margin_start(10);
        content.set_margin_end(10);
        for (k, v) in [
            ("Created", created),
            ("Modified", updated),
            ("Words", words.to_string()),
            ("Characters", chars.to_string()),
        ] {
            let row = GtkBox::new(Orientation::Horizontal, 16);
            row.append(
                &Label::builder()
                    .label(k)
                    .halign(Align::Start)
                    .hexpand(true)
                    .css_classes(["al-info-key"])
                    .build(),
            );
            row.append(&Label::builder().label(v).halign(Align::End).build());
            content.append(&row);
        }
        let delete = danger_menu_item("Delete note…");
        delete.set_margin_top(6);
        {
            let this = self.clone();
            let popover = popover.clone();
            delete.connect_clicked(move |_| {
                popover.popdown();
                if let Some(f) = this.inner.on_delete.borrow().as_ref() {
                    f(note_id);
                }
            });
        }
        content.append(&delete);
        popover.set_child(Some(&content));
        popover.popup();
    }

    // --- view mode ---------------------------------------------------------

    fn wire_view_mode_toggle(&self, button: &gtk::Button) {
        let this = self.clone();
        button.connect_clicked(move |_| this.toggle_mode());
    }

    /// Flip between editing and reading (pill / `Ctrl+E`).
    pub fn toggle_mode(&self) {
        if self.inner.current_note.borrow().is_none() {
            return;
        }
        let state = self.inner.state.clone();
        let new_mode = {
            let mut mode = state.view_mode.borrow_mut();
            *mode = match *mode {
                ViewMode::Source => ViewMode::Preview,
                ViewMode::Preview => ViewMode::Source,
            };
            *mode
        };
        self.apply_view_mode(new_mode, &state);
    }

    /// Jump straight to a given mode (as opposed to [`Self::toggle_mode`],
    /// which flips to whichever one you're not in) — used by the right-click
    /// "Edit mode" / "Read mode" menu, where either item should land you in
    /// that exact mode even if you're already there.
    pub fn set_mode(&self, mode: ViewMode) {
        if self.inner.current_note.borrow().is_none() {
            return;
        }
        if *self.inner.state.view_mode.borrow() == mode {
            return;
        }
        *self.inner.state.view_mode.borrow_mut() = mode;
        let state = self.inner.state.clone();
        self.apply_view_mode(mode, &state);
    }

    /// Add "Edit mode" / "Read mode" to the native right-click (and Menu
    /// key) context menu of both the source and preview text views, next to
    /// Cut/Copy/Paste — rather than replacing that menu with a custom one.
    fn wire_mode_context_menu(&self) {
        let group = gio::SimpleActionGroup::new();

        let edit_action = gio::SimpleAction::new("edit-mode", None);
        {
            let this = self.clone();
            edit_action.connect_activate(move |_, _| this.set_mode(ViewMode::Source));
        }
        group.add_action(&edit_action);

        let read_action = gio::SimpleAction::new("read-mode", None);
        {
            let this = self.clone();
            read_action.connect_activate(move |_, _| this.set_mode(ViewMode::Preview));
        }
        group.add_action(&read_action);

        let section = gio::Menu::new();
        section.append(Some("Edit mode"), Some("al-view-mode.edit-mode"));
        section.append(Some("Read mode"), Some("al-view-mode.read-mode"));
        let menu = gio::Menu::new();
        menu.append_section(None, &section);

        for view in [&self.inner.source_view, &self.inner.preview_view] {
            view.insert_action_group("al-view-mode", Some(&group));
            view.set_extra_menu(Some(&menu));
        }
    }

    fn apply_view_mode(&self, mode: ViewMode, state: &SharedState) {
        let inner = &self.inner;
        // The pill names the mode you would switch *to*.
        inner.view_mode_label.set_label(match mode {
            ViewMode::Source => "Read",
            ViewMode::Preview => "Edit",
        });
        // Formatting buttons edit the Markdown source, which isn't visible
        // (or focused) while previewing.
        inner.toolbar.widget.set_sensitive(mode == ViewMode::Source);
        if inner.current_note.borrow().is_none() {
            inner.stack.set_visible_child_name("empty");
            return;
        }
        match mode {
            ViewMode::Source => {
                // Land the caret on the region the reader was looking at in
                // the preview (only if they actually moved it).
                self.sync_source_to_preview();
                inner.stack.set_visible_child_name("source");
                inner.source_view.grab_focus();
                inner.find_bar.set_target(
                    &inner.source_buffer,
                    &inner.source_view,
                    &inner.source_search_tag,
                    &inner.source_active_search_tag,
                    true,
                );
            }
            ViewMode::Preview => {
                let text = inner.source_buffer.text(
                    &inner.source_buffer.start_iter(),
                    &inner.source_buffer.end_iter(),
                    false,
                );
                // Viewport first: the preview renders one screenful of the
                // region visible in the editor right now, the rest follows
                // in the background (see `aletheia-render-gtk`).
                if inner.fresh_preview.replace(false) {
                    inner.preview_moved.set(false);
                    inner.preview.render_new(&text, None);
                } else {
                    // Anchor on the caret when it is on screen, so reading
                    // lands where you were typing; else on the top line.
                    let hint = self
                        .source_caret_fraction()
                        .or_else(|| self.source_top_fraction());
                    inner.last_view_hint.set(hint);
                    inner.preview_moved.set(false);
                    inner.preview.render_at(&text, hint);
                }
                inner.stack.set_visible_child_name("preview");
                inner.find_bar.set_target(
                    inner.preview.buffer(),
                    &inner.preview_view,
                    &inner.preview_search_tag,
                    &inner.preview_active_search_tag,
                    false,
                );
            }
        }
        let _ = state;
    }

    /// Fraction (0..1) of the way through `view`'s text at which its visible
    /// area starts, or `None` if the view isn't on screen.
    fn top_fraction(view: &TextView) -> Option<f64> {
        if !view.is_mapped() {
            return None;
        }
        let buffer = view.buffer();
        let total = buffer.char_count();
        if total <= 0 {
            return None;
        }
        let rect = view.visible_rect();
        let iter = view.iter_at_location(rect.x(), rect.y())?;
        Some((iter.offset() as f64 / total as f64).clamp(0.0, 1.0))
    }

    fn source_top_fraction(&self) -> Option<f64> {
        Self::top_fraction(&self.inner.source_view)
    }

    /// Fraction of the way through the source at which the caret sits, but
    /// only if the caret line is currently visible in the editor.
    fn source_caret_fraction(&self) -> Option<f64> {
        let view = &self.inner.source_view;
        if !view.is_mapped() {
            return None;
        }
        let buf = view.buffer();
        let total = buf.char_count();
        if total <= 0 {
            return None;
        }
        let iter = buf.iter_at_mark(&buf.get_insert());
        let loc = view.iter_location(&iter);
        let vis = view.visible_rect();
        if vis.height() <= 1 || loc.y() < vis.y() || loc.y() + loc.height() > vis.y() + vis.height()
        {
            return None;
        }
        Some((iter.offset() as f64 / total as f64).clamp(0.0, 1.0))
    }

    /// Coming back from the preview. If the reader did not scroll it, nothing
    /// moves: the caret and the editor's scroll position are exactly as they
    /// were. If they did, put the caret on the source line that holds the
    /// text at the top of the preview (matched by its words, which survives
    /// the preview being a different length than the Markdown), falling back
    /// to the proportional position.
    fn sync_source_to_preview(&self) {
        let inner = &self.inner;
        if inner.fresh_preview.get() || !inner.preview_moved.get() {
            return;
        }
        let Some(now) = Self::top_fraction(&inner.preview_view) else {
            return;
        };
        let buf = &inner.source_buffer;
        let estimate = (now * buf.char_count() as f64) as i32;
        let offset = self.anchor_in_source(estimate).unwrap_or(estimate);
        let mut iter = buf.iter_at_offset(offset);
        iter.set_line_offset(0);
        buf.place_cursor(&iter);
        inner
            .source_view
            .scroll_to_iter(&mut iter, 0.0, true, 0.0, 0.1);
        inner.last_view_hint.set(Some(now));
        inner.preview_moved.set(false);
    }

    /// Char offset of the source line whose text matches the first
    /// non-trivial line visible at the top of the preview; among several
    /// matches the one closest to `estimate`.
    fn anchor_in_source(&self, estimate: i32) -> Option<i32> {
        let inner = &self.inner;
        let view = &inner.preview_view;
        let rect = view.visible_rect();
        let mut line_iter = view.iter_at_location(rect.x(), rect.y())?;
        let pbuf = view.buffer();
        let mut needle = String::new();
        for _ in 0..40 {
            let mut start = line_iter;
            start.set_line_offset(0);
            let mut end = start;
            if !end.ends_line() {
                end.forward_to_line_end();
            }
            let t = pbuf.text(&start, &end, false);
            let t = t.trim();
            if t.chars().filter(|c| c.is_alphanumeric()).count() >= 4 {
                needle = t.to_lowercase();
                break;
            }
            if !line_iter.forward_line() {
                break;
            }
        }
        if needle.is_empty() {
            return None;
        }
        let sbuf = &inner.source_buffer;
        let text = sbuf.text(&sbuf.start_iter(), &sbuf.end_iter(), false);
        let mut best: Option<(i32, i32)> = None; // (distance, line start offset)
        let mut offset = 0i32;
        for line in text.split('\n') {
            let len = line.chars().count() as i32;
            let plain: String = line
                .chars()
                .filter(|c| !matches!(c, '#' | '*' | '_' | '`' | '>' | '~' | '=' | '^'))
                .collect();
            if plain.trim().to_lowercase().contains(&needle) {
                let d = (offset - estimate).abs();
                if best.map_or(true, |(bd, _)| d < bd) {
                    best = Some((d, offset));
                }
            }
            offset += len + 1;
        }
        best.map(|(_, o)| o)
    }

    // --- title + autosave -------------------------------------------------

    fn wire_title_entry(&self, state: &SharedState) {
        let state = state.clone();
        let this = self.clone();
        self.inner.title_entry.connect_changed(move |entry| {
            if this.inner.suppress_change_handler.get() {
                return;
            }
            let Some(note_id) = *this.inner.current_note.borrow() else {
                return;
            };
            let updated = {
                let mut ws = state.workspace.borrow_mut();
                ws.note_mut(note_id).ok().map(|note| {
                    note.rename(entry.text().to_string());
                    note.clone()
                })
            };
            if let Some(updated) = updated {
                if let Err(e) = state.store.save_note(&updated) {
                    log::error!("failed to save title: {e}");
                }
                this.notify_saved();
            }
        });
        // Enter in the title jumps into the body.
        let this = self.clone();
        self.inner.title_entry.connect_activate(move |_| {
            if *this.inner.state.view_mode.borrow() == ViewMode::Source {
                this.inner.source_view.grab_focus();
            }
        });
    }

    /// Debounced autosave: every buffer change resets a timer; only the
    /// *last* keystroke in a burst actually fires the save.
    fn wire_autosave(&self, state: &SharedState) {
        let state = state.clone();
        let this = self.clone();
        self.inner.source_buffer.connect_changed(move |_| {
            if this.inner.suppress_change_handler.get() {
                return;
            }
            this.inner.find_bar.refresh_if_open();
            if let Some(src) = this.inner.autosave_source.borrow_mut().take() {
                src.remove();
            }
            let state = state.clone();
            let this2 = this.clone();
            let id = glib::timeout_add_local(
                std::time::Duration::from_millis(AUTOSAVE_DEBOUNCE_MS as u64),
                move || {
                    // The source is firing right now; forget its id so
                    // `flush_pending_autosave` doesn't try to remove it.
                    let _ = this2.inner.autosave_source.borrow_mut().take();
                    this2.save_buffer(&state);
                    glib::ControlFlow::Break
                },
            );
            *this.inner.autosave_source.borrow_mut() = Some(id);
        });
    }

    /// Immediately persist the buffer **if an edit is pending**, bypassing
    /// the debounce timer. Called when switching notes and on window close
    /// so the last few hundred milliseconds of typing are never lost.
    pub fn flush_pending_autosave(&self, state: &SharedState) {
        // Only write if an edit is actually pending. Without this check,
        // merely *opening* notes would re-save the previous note and bump
        // its `updated_at`, constantly reshuffling the note list.
        let had_pending = match self.inner.autosave_source.borrow_mut().take() {
            Some(src) => {
                src.remove();
                true
            }
            None => false,
        };
        if had_pending {
            self.save_buffer(state);
        }
    }

    fn save_buffer(&self, state: &SharedState) {
        if self.inner.current_note.borrow().is_none() {
            return;
        }
        let text = self
            .inner
            .source_buffer
            .text(
                &self.inner.source_buffer.start_iter(),
                &self.inner.source_buffer.end_iter(),
                false,
            )
            .to_string();
        state.save_current_note_body(&text);
        if *state.view_mode.borrow() == ViewMode::Preview {
            // Unchanged text is a no-op; otherwise only the changed tail of
            // the note is rebuilt. Find results refresh when it completes.
            self.inner.preview.render(&text);
        }
        self.notify_saved();
    }

    // --- keyboard ---------------------------------------------------------

    fn wire_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = self.clone();
        keys.connect_key_pressed(move |_, keyval, _, mods| {
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let alt = mods.contains(gdk::ModifierType::ALT_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);

            // Formatting shortcuts live in `mdkeys`, shared with the text editor.
            if mdkeys::handle_key(
                this.inner.source_buffer.upcast_ref(),
                this.inner.source_view.upcast_ref(),
                keyval,
                mods,
            ) {
                this.inner.source_view.grab_focus();
                return glib::Propagation::Stop;
            }

            if ctrl && !alt {
                if !shift {
                    if matches!(keyval, gdk::Key::z | gdk::Key::Z) {
                        let buffer = &this.inner.source_buffer;
                        if buffer.can_undo() {
                            buffer.undo();
                        }
                        return glib::Propagation::Stop;
                    }
                    if matches!(keyval, gdk::Key::y | gdk::Key::Y) {
                        let buffer = &this.inner.source_buffer;
                        if buffer.can_redo() {
                            buffer.redo();
                        }
                        return glib::Propagation::Stop;
                    }
                } else {
                    if matches!(keyval, gdk::Key::i | gdk::Key::I) {
                        this.open_image_picker();
                        return glib::Propagation::Stop;
                    }
                    if matches!(keyval, gdk::Key::z | gdk::Key::Z) {
                        let buffer = &this.inner.source_buffer;
                        if buffer.can_redo() {
                            buffer.redo();
                        }
                        return glib::Propagation::Stop;
                    }
                }
            }

            glib::Propagation::Proceed
        });
        self.inner.source_view.add_controller(keys);

        let preview_keys = gtk::EventControllerKey::new();
        preview_keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = self.clone();
        preview_keys.connect_key_pressed(move |_, keyval, _, mods| {
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            let alt = mods.contains(gdk::ModifierType::ALT_MASK);
            if ctrl && shift && !alt && matches!(keyval, gdk::Key::i | gdk::Key::I) {
                this.open_image_picker();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.inner.preview_view.add_controller(preview_keys);
    }


    // --- toolbar ----------------------------------------------------------

    fn wire_toolbar(&self) {
        let wrap = |this: &Self, prefix: &'static str, suffix: &'static str| {
            let this = this.clone();
            move || this.wrap_selection(prefix, suffix)
        };
        let line_prefix = |this: &Self, prefix: &'static str| {
            let this = this.clone();
            move || this.toggle_line_prefix(prefix)
        };
        let tb = &self.inner.toolbar;

        tb.connect(Action::Bold, wrap(self, "**", "**"));
        tb.connect(Action::Italic, wrap(self, "*", "*"));
        tb.connect(Action::Underline, wrap(self, "<u>", "</u>"));
        tb.connect(Action::Strikethrough, wrap(self, "~~", "~~"));
        tb.connect(Action::Highlight, wrap(self, "==", "=="));
        tb.connect(Action::Superscript, wrap(self, "^", "^"));
        tb.connect(Action::Subscript, wrap(self, "~", "~"));
        tb.connect(Action::Code, wrap(self, "`", "`"));
        tb.connect(Action::Link, wrap(self, "[", "](url)"));
        tb.connect(Action::Image, {
            let this = self.clone();
            move || this.open_image_picker()
        });

        tb.connect(Action::Heading, {
            let this = self.clone();
            move || this.cycle_heading()
        });
        tb.connect(Action::ListBullet, line_prefix(self, "- "));
        tb.connect(Action::ListOrdered, line_prefix(self, "1. "));
        tb.connect(Action::ListTask, line_prefix(self, "- [ ] "));
        tb.connect(Action::Quote, line_prefix(self, "> "));
        tb.connect(Action::Divider, {
            let this = self.clone();
            move || this.insert_block("\n\n---\n\n", 0)
        });
        tb.connect(Action::CodeBlock, {
            let this = self.clone();
            // Leave the caret on the empty line inside the fence.
            move || this.insert_block("\n```\n\n```\n", 5)
        });
        tb.connect(Action::Table, {
            let this = self.clone();
            move || this.insert_block("\n| Column A | Column B |\n| --- | --- |\n| | |\n", 0)
        });
        tb.connect(Action::Indent, {
            let this = self.clone();
            move || this.shift_line(true)
        });
        tb.connect(Action::Outdent, {
            let this = self.clone();
            move || this.shift_line(false)
        });
        tb.connect(Action::Undo, {
            let buf = self.inner.source_buffer.clone();
            move || {
                if buf.can_undo() {
                    buf.undo();
                }
            }
        });
        tb.connect(Action::Redo, {
            let buf = self.inner.source_buffer.clone();
            move || {
                if buf.can_redo() {
                    buf.redo();
                }
            }
        });
    }

    /// Light up toolbar buttons for the formatting around the caret.
    fn wire_toolbar_state(&self) {
        let this = self.clone();
        self.inner
            .source_buffer
            .connect_notify_local(Some("cursor-position"), move |buf, _| {
                let cursor = buf.iter_at_mark(&buf.get_insert());
                let mut start = cursor;
                start.set_line_offset(0);
                let mut end = cursor;
                if !end.ends_line() {
                    end.forward_to_line_end();
                }
                let line = buf.text(&start, &end, false).to_string();
                let col = cursor.line_offset().max(0) as usize;
                let tb = &this.inner.toolbar;

                tb.set_active(Action::Bold, inside_delimited(&line, col, "**"));
                tb.set_active(Action::Italic, inside_delimited(&line, col, "*"));
                tb.set_active(Action::Strikethrough, inside_delimited(&line, col, "~~"));
                tb.set_active(Action::Highlight, inside_delimited(&line, col, "=="));
                tb.set_active(Action::Code, inside_delimited(&line, col, "`"));
                let before: String = line.chars().take(col).collect();
                let after: String = line.chars().skip(col).collect();
                let in_underline = before
                    .rfind("<u>")
                    .is_some_and(|open| before.rfind("</u>").map_or(true, |close| close < open))
                    && after.contains("</u>");
                tb.set_active(Action::Underline, in_underline);
                tb.set_active(Action::Heading, heading_level(&line) > 0);
                let list = parse_list_prefix(&line);
                tb.set_active(
                    Action::ListBullet,
                    list.as_ref().is_some_and(|p| {
                        p.task.is_none()
                            && !p.marker.chars().next().is_some_and(|c| c.is_ascii_digit())
                    }),
                );
                tb.set_active(
                    Action::ListOrdered,
                    list.as_ref().is_some_and(|p| {
                        p.marker.chars().next().is_some_and(|c| c.is_ascii_digit())
                    }),
                );
                tb.set_active(
                    Action::ListTask,
                    list.as_ref().is_some_and(|p| p.task.is_some()),
                );
                tb.set_active(Action::Quote, line.trim_start().starts_with('>'));
            });
    }

    /// Wrap the selection in `prefix`/`suffix`; if it is already wrapped,
    /// unwrap it instead. With no selection, insert an empty pair and put
    /// the caret between the delimiters.
    fn wrap_selection(&self, prefix: &str, suffix: &str) {
        let (b, v) = (&self.inner.source_buffer, &self.inner.source_view);
        mdkeys::wrap_selection(b.upcast_ref(), v.upcast_ref(), prefix, suffix);
    }

    /// Open the native file chooser and insert a local image as a Markdown
    /// file URI. The renderer then loads it asynchronously through GIO.
    fn open_image_picker(&self) {
        let parent = self
            .inner
            .widget
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok());
        let chooser = gtk::FileDialog::new();
        chooser.set_title("Insert image");
        chooser.set_accept_label(Some("Insert"));
        chooser.set_modal(true);
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Image files"));
        filter.add_mime_type("image/*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        chooser.set_filters(Some(&filters));
        chooser.set_default_filter(Some(&filter));

        let this = self.clone();
        chooser.open(
            parent.as_ref(),
            None::<&gio::Cancellable>,
            move |result| match result {
                Ok(file) => {
                    let uri = file.uri();
                    let markdown_uri = uri.as_str().replace('(', "%28").replace(')', "%29");
                    this.insert_block(&format!("\n![image]({markdown_uri})\n"), 0);
                }
                Err(error) if error.matches(gio::IOErrorEnum::Cancelled) => {}
                Err(error) => log::warn!("could not open image picker: {error}"),
            },
        );
    }

    /// Write a GUI-selected image width back to the source Markdown. The
    /// source-buffer change goes through the existing autosave/undo path.
    fn persist_image_attrs(&self, src: &str, alt: &str, width: u32, offset: i32) {
        let buffer = &self.inner.source_buffer;
        let body = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string();
        let Some(updated) = update_image_attrs_in_source(&body, src, alt, width, offset) else {
            return;
        };
        if updated == body {
            return;
        }

        let cursor_offset = buffer.iter_at_mark(&buffer.get_insert()).offset();
        buffer.begin_user_action();
        let mut start = buffer.start_iter();
        let mut end = buffer.end_iter();
        buffer.delete(&mut start, &mut end);
        let mut iter = buffer.start_iter();
        buffer.insert(&mut iter, &updated);
        let cursor = buffer.iter_at_offset(cursor_offset.min(buffer.char_count()));
        buffer.place_cursor(&cursor);
        buffer.end_user_action();
    }

    /// Insert a block of text at the caret; `back` moves the caret that
    /// many characters back from the end of the inserted text.
    fn insert_block(&self, text: &str, back: i32) {
        let (b, v) = (&self.inner.source_buffer, &self.inner.source_view);
        mdkeys::insert_block(b.upcast_ref(), v.upcast_ref(), text, back);
    }

    /// Add `prefix` at the start of the current line, or remove it if the
    /// line already has it. For the list prefixes (`- `, `1. `, `- [ ] `)
    /// the same kind toggles off, and a *different* list kind is replaced.
    fn toggle_line_prefix(&self, prefix: &str) {
        let (b, v) = (&self.inner.source_buffer, &self.inner.source_view);
        mdkeys::toggle_line_prefix(b.upcast_ref(), v.upcast_ref(), prefix);
    }

    /// H1 -> H2 -> H3 -> plain text -> H1 ... on the current line.
    fn cycle_heading(&self) {
        let (b, v) = (&self.inner.source_buffer, &self.inner.source_view);
        mdkeys::cycle_heading(b.upcast_ref(), v.upcast_ref());
    }

    /// Indent / outdent the current line (nested list items need 2 spaces
    /// under a bullet, 3 under a number).
    fn shift_line(&self, indent: bool) {
        let (b, v) = (&self.inner.source_buffer, &self.inner.source_view);
        mdkeys::shift_line(b.upcast_ref(), v.upcast_ref(), indent);
    }

    // --- links in the rendered view ------------------------------------------

    /// Click a link in the rendered view to open it in the default
    /// browser; hovering one shows a pointer cursor.
    fn wire_preview_links(&self) {
        let view = self.inner.preview_view.clone();

        let href_at = {
            let this = self.clone();
            let view = view.clone();
            move |x: f64, y: f64| -> Option<String> {
                let (bx, by) =
                    view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
                let iter = view.iter_at_location(bx, by)?;
                this.inner.preview.href_at_iter(&iter)
            }
        };

        let click = gtk::GestureClick::new();
        click.set_button(1);
        {
            let href_at = href_at.clone();
            let view = view.clone();
            click.connect_released(move |_, _, x, y| {
                // Finishing a drag-select over a link is not a click.
                if view.buffer().has_selection() {
                    return;
                }
                if let Some(href) = href_at(x, y) {
                    open_link(&href);
                }
            });
        }
        view.add_controller(click);

        let motion = gtk::EventControllerMotion::new();
        {
            let view = view.clone();
            motion.connect_motion(move |_, x, y| {
                let name = if href_at(x, y).is_some() {
                    "pointer"
                } else {
                    "text"
                };
                view.set_cursor_from_name(Some(name));
            });
        }
        view.add_controller(motion);
    }
}

/// Open `href` with the desktop's default handler — only for schemes that
/// are safe to hand off (web and mail links).
fn open_link(href: &str) {
    let lower = href.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:"))
    {
        log::info!("not opening link with unsupported scheme: {href}");
        return;
    }
    if let Err(e) = gio::AppInfo::launch_default_for_uri(href.trim(), gio::AppLaunchContext::NONE) {
        log::warn!("could not open {href}: {e}");
    }
}

/// Update the width extension on the matching Markdown or HTML image.
/// Matching both `src` and `alt` avoids changing another occurrence of the
/// same asset when a note contains more than one image.
/// `{width=480}` or `{width=480 x=-120}` (x omitted when centred).
fn image_attr_text(width: u32, offset: i32) -> String {
    if offset == 0 {
        format!("{{width={width}}}")
    } else {
        format!("{{width={width} x={offset}}}")
    }
}

#[allow(dead_code)]
fn update_image_width_in_source(source: &str, src: &str, alt: &str, width: u32) -> Option<String> {
    update_image_attrs_in_source(source, src, alt, width, 0)
}

/// Shared with the secret vault (`crate::vault`), which renders its notes
/// through the same `aletheia-render-gtk` engine and needs the same
/// write-the-resized-width-back-into-Markdown behavior for inline images.
pub(crate) fn update_image_attrs_in_source(
    source: &str,
    src: &str,
    alt: &str,
    width: u32,
    offset: i32,
) -> Option<String> {
    {
        let mut cursor = 0usize;
        let marker = format!("![{alt}](");
        while cursor < source.len() {
            let Some(found_at) = source[cursor..].find(&marker) else {
                break;
            };
            let start = cursor + found_at;
            let destination_start = start + marker.len();
            let Some((destination_end, close)) =
                markdown_image_destination_end(source, destination_start)
            else {
                cursor = destination_start;
                continue;
            };
            let destination = source[destination_start..destination_end]
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>');
            if destination == src {
                let after = close + 1;
                let suffix = &source[after..];
                let mut updated = source.to_string();
                if suffix.starts_with('{') {
                    if let Some(end_rel) = suffix.find('}') {
                        let attr = &suffix[1..end_rel];
                        let t = attr.trim_start();
                        if t.starts_with("width") || t.starts_with("x=") {
                            updated.replace_range(
                                after..after + end_rel + 1,
                                &image_attr_text(width, offset),
                            );
                            return Some(updated);
                        }
                    }
                }
                updated.insert_str(after, &image_attr_text(width, offset));
                return Some(updated);
            }
            cursor = close + 1;
        }
    }

    // Raw HTML <img> nodes are supported too. Parse just the `src`, `alt`
    // and `width` attributes, preserving every other attribute verbatim.
    let lower = source.to_ascii_lowercase();
    let mut cursor = 0usize;
    while cursor < source.len() {
        let Some(offset) = lower[cursor..].find("<img") else {
            break;
        };
        let start = cursor + offset;
        let Some(end_rel) = source[start..].find('>') else {
            break;
        };
        let end = start + end_rel + 1;
        let tag = &source[start..end];
        if html_attribute_value(tag, "src").as_deref() == Some(src)
            && html_attribute_value(tag, "alt").as_deref().unwrap_or("") == alt
        {
            let mut updated_tag = tag.to_string();
            if let Some((value_start, value_end, quote)) = html_attribute_value_range(tag, "width")
            {
                let replacement = if quote == '\0' {
                    width.to_string()
                } else {
                    format!("{width}")
                };
                updated_tag.replace_range(value_start..value_end, &replacement);
            } else {
                let insertion = if tag[..tag.len() - 1].trim_end().ends_with('/') {
                    tag[..tag.len() - 1].trim_end().len()
                } else {
                    tag.len() - 1
                };
                updated_tag.insert_str(insertion, &format!(" width=\"{width}\""));
            }
            let mut updated = source.to_string();
            updated.replace_range(start..end, &updated_tag);
            return Some(updated);
        }
        cursor = end;
    }
    None
}

/// Return the end of a Markdown image destination and the outer closing
/// parenthesis, respecting escaped and nested parentheses plus an optional
/// quoted title. This mirrors the parser so paths such as `photo(2).png`
/// remain resizable from the GUI.
fn markdown_image_destination_end(source: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut i = start;
    let mut nested = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'(' => {
                nested += 1;
                i += 1;
            }
            b')' if nested > 0 => {
                nested -= 1;
                i += 1;
            }
            b')' if nested == 0 => return Some((i, i)),
            b' ' | b'\t' if nested == 0 => break,
            _ => i += 1,
        }
    }
    let destination_end = i;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) == Some(&b'"') {
        i += 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
            } else if bytes[i] == b'"' {
                i += 1;
                break;
            } else {
                i += 1;
            }
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    (bytes.get(i) == Some(&b')')).then_some((destination_end, i))
}

fn html_attribute_value(tag: &str, wanted: &str) -> Option<String> {
    let (start, end, _) = html_attribute_value_range(tag, wanted)?;
    Some(tag[start..end].to_string())
}

/// Returns the byte range of the raw attribute value and its quote kind
/// (`'`, `"`, or NUL for an unquoted value).
fn html_attribute_value_range(tag: &str, wanted: &str) -> Option<(usize, usize, char)> {
    let bytes = tag.as_bytes();
    let mut i = 1usize;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_' | b':'))
        {
            i += 1;
        }
        if name_start == i {
            i += 1;
            continue;
        }
        let name = tag[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let (value_start, value_end, quote) = if bytes[i] == b'\'' || bytes[i] == b'\"' {
            let q = bytes[i] as char;
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != q as u8 {
                i += 1;
            }
            let value_end = i;
            if i < bytes.len() {
                i += 1;
            }
            (value_start, value_end, q)
        } else {
            let value_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            (value_start, i, '\0')
        };
        if name == wanted {
            return Some((value_start, value_end, quote));
        }
    }
    None
}

#[cfg(test)]
mod image_width_tests {
    use super::update_image_width_in_source;

    #[test]
    fn writes_and_updates_markdown_image_width() {
        assert_eq!(
            update_image_width_in_source("![chart](chart.png)", "chart.png", "chart", 480)
                .as_deref(),
            Some("![chart](chart.png){width=480}"),
        );
        assert_eq!(
            update_image_width_in_source(
                "![chart](chart.png){width=320}",
                "chart.png",
                "chart",
                560
            )
            .as_deref(),
            Some("![chart](chart.png){width=560}"),
        );
    }

    #[test]
    fn resizes_markdown_image_destinations_with_parentheses_and_titles() {
        assert_eq!(
            update_image_width_in_source(
                "![chart](photos/chart(2).png \"Chart\")",
                "photos/chart(2).png",
                "chart",
                640
            )
            .as_deref(),
            Some("![chart](photos/chart(2).png \"Chart\"){width=640}"),
        );
    }

    #[test]
    fn writes_and_updates_html_image_width() {
        assert_eq!(
            update_image_width_in_source(
                "<img src='chart.png' alt='chart'>",
                "chart.png",
                "chart",
                480
            )
            .as_deref(),
            Some("<img src='chart.png' alt='chart' width=\"480\">"),
        );
        assert_eq!(
            update_image_width_in_source(
                "<img src=chart.png alt=chart width=320>",
                "chart.png",
                "chart",
                560
            )
            .as_deref(),
            Some("<img src=chart.png alt=chart width=560>"),
        );
    }
}

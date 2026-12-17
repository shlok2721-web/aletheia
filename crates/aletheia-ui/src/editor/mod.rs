//! [`EditorPane`] — the right-hand column: breadcrumb + title, the
//! View-Mode-toggleable body (raw Markdown source while editing, rendered
//! preview via `aletheia-render-gtk` otherwise), and the bottom formatting
//! toolbar. This is the most intricate panel; see inline comments for the
//! autosave and formatting-insertion strategy.

mod toolbar;
pub use toolbar::{Action, Toolbar};

use crate::state::{SharedState, ViewMode};
use crate::widgets::IconButton;
use aletheia_core::NoteId;
use aletheia_icons::IconName;
use aletheia_render_gtk::{MarkdownBuffer, Theme};
use gtk::prelude::*;
use gtk::{
    Align, Box as GtkBox, Entry, Label, Orientation, ScrolledWindow, Stack, TextBuffer, TextView,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How long to wait after the last keystroke before persisting to
/// `aletheia-storage` and re-indexing for search. Long enough to not
/// thrash SQLite on every character, short enough that a crash loses at
/// most a fraction of a second of typing.
const AUTOSAVE_DEBOUNCE_MS: u32 = 400;

struct Inner {
    widget: GtkBox,
    breadcrumb: Label,
    title_entry: Entry,
    view_mode_pill: gtk::Button,
    view_mode_label: Label,
    stack: Stack,
    source_buffer: TextBuffer,
    preview: MarkdownBuffer,
    toolbar: Toolbar,
    current_note: RefCell<Option<NoteId>>,
    autosave_source: RefCell<Option<glib::SourceId>>,
    /// Guards against the programmatic `source_buffer.set_text(...)` done
    /// by `load_note` re-triggering the "changed" handler (which would
    /// otherwise immediately schedule an autosave of a note onto itself,
    /// and more importantly would stomp `updated_at` just from switching
    /// notes).
    suppress_change_handler: Cell<bool>,
    on_saved: RefCell<Option<Box<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct EditorPane {
    inner: Rc<Inner>,
}

impl EditorPane {
    pub fn new(state: &SharedState) -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 0);
        widget.add_css_class("al-editor-pane");
        widget.set_hexpand(true);

        // --- header: breadcrumb, title, view-mode + icon row ------------
        let header = GtkBox::new(Orientation::Vertical, 4);
        header.set_margin_top(14);
        header.set_margin_start(20);
        header.set_margin_end(20);

        let top_row = GtkBox::new(Orientation::Horizontal, 6);
        let breadcrumb = Label::builder()
            .label("")
            .halign(Align::Start)
            .hexpand(true)
            .css_classes(["al-editor-breadcrumb"])
            .build();
        top_row.append(&breadcrumb);

        let view_mode_label = Label::new(Some("View Mode"));
        let view_mode_pill = gtk::Button::builder()
            .css_classes(["al-view-mode-pill"])
            .child(&view_mode_label)
            .build();
        top_row.append(&view_mode_pill);

        for icon in [
            IconName::Search,
            IconName::Tag,
            IconName::Pin,
            IconName::Star,
            IconName::History,
            IconName::Info,
            IconName::Command,
            IconName::Fullscreen,
        ] {
            let btn = IconButton::with_size(icon, 15);
            btn.set_css_classes(&["al-titlebar-icon-button"]);
            top_row.append(&btn.widget);
        }
        header.append(&top_row);

        let title_entry = Entry::builder()
            .placeholder_text("Untitled")
            .css_classes(["al-editor-title-entry"])
            .has_frame(false)
            .build();
        header.append(&title_entry);
        widget.append(&header);

        let sep = gtk::Separator::new(Orientation::Horizontal);
        sep.add_css_class("al-toolbar-separator");
        widget.append(&sep);

        // --- body: stack of [source editor] / [rendered preview] -------
        let source_buffer = TextBuffer::new(None);
        source_buffer.set_enable_undo(true);
        let source_view = TextView::builder()
            .buffer(&source_buffer)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(16)
            .bottom_margin(16)
            .left_margin(20)
            .right_margin(20)
            .css_classes(["al-editor-textview"])
            .build();
        let source_scroller = ScrolledWindow::builder()
            .vexpand(true)
            .child(&source_view)
            .build();

        let preview = MarkdownBuffer::new(Theme::dark());
        let preview_view = TextView::builder()
            .buffer(preview.buffer())
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(16)
            .bottom_margin(16)
            .left_margin(20)
            .right_margin(20)
            .css_classes(["al-editor-textview"])
            .build();
        let preview_scroller = ScrolledWindow::builder()
            .vexpand(true)
            .child(&preview_view)
            .build();

        let stack = Stack::new();
        stack.add_named(&source_scroller, Some("source"));
        stack.add_named(&preview_scroller, Some("preview"));
        stack.set_visible_child_name("source");
        widget.append(&stack);

        // --- bottom toolbar -----------------------------------------------
        let toolbar = Toolbar::new();
        widget.append(&toolbar.widget);

        let this = Self {
            inner: Rc::new(Inner {
                widget,
                breadcrumb,
                title_entry,
                view_mode_pill: view_mode_pill.clone(),
                view_mode_label,
                stack,
                source_buffer,
                preview,
                toolbar,
                current_note: RefCell::new(None),
                autosave_source: RefCell::new(None),
                suppress_change_handler: Cell::new(false),
                on_saved: RefCell::new(None),
            }),
        };

        this.wire_view_mode_toggle(state, &view_mode_pill);
        this.wire_autosave(state);
        this.wire_title_entry(state);
        this.wire_toolbar(state);

        // Make the stack / pill / toolbar agree with the initial mode.
        let initial_mode = *state.view_mode.borrow();
        this.apply_view_mode(initial_mode, state);

        this
    }

    pub fn widget(&self) -> &GtkBox {
        &self.inner.widget
    }

    /// Called by `AppWindow` so the editor can ask the note list to
    /// refresh its row (title/time) after an autosave completes.
    pub fn connect_saved(&self, f: impl Fn() + 'static) {
        *self.inner.on_saved.borrow_mut() = Some(Box::new(f));
    }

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

    fn load_note_in_mode(&self, note_id: NoteId, state: &SharedState, mode: ViewMode) {
        self.flush_pending_autosave(state);

        *self.inner.current_note.borrow_mut() = Some(note_id);
        *state.selected_note.borrow_mut() = Some(note_id);

        let ws = state.workspace.borrow();
        let Ok(note) = ws.note(note_id) else {
            log::warn!("load_note: note {note_id} not found");
            return;
        };

        self.inner.suppress_change_handler.set(true);
        self.inner.title_entry.set_text(&note.title);
        self.inner.source_buffer.set_text(&note.body);
        self.inner.suppress_change_handler.set(false);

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
                format!("{}  ·  + Tags", chain.join(" / "))
            }
            None => "All Notes  ·  + Tags".to_string(),
        };
        self.inner.breadcrumb.set_label(&breadcrumb_text);

        drop(ws);
        *state.view_mode.borrow_mut() = mode;
        self.apply_view_mode(mode, state);
    }

    fn wire_view_mode_toggle(&self, state: &SharedState, button: &gtk::Button) {
        let this = self.clone();
        let state = state.clone();
        button.connect_clicked(move |_| {
            let mut mode = state.view_mode.borrow_mut();
            *mode = match *mode {
                ViewMode::Source => ViewMode::Preview,
                ViewMode::Preview => ViewMode::Source,
            };
            let new_mode = *mode;
            drop(mode);
            this.apply_view_mode(new_mode, &state);
        });
    }

    fn apply_view_mode(&self, mode: ViewMode, state: &SharedState) {
        self.inner.view_mode_label.set_label(match mode {
            ViewMode::Source => "View Mode",
            ViewMode::Preview => "Edit Mode",
        });
        // Formatting buttons edit the Markdown source, which isn't visible
        // (or focused) while previewing.
        self.inner
            .toolbar
            .widget
            .set_sensitive(mode == ViewMode::Source);
        match mode {
            ViewMode::Source => self.inner.stack.set_visible_child_name("source"),
            ViewMode::Preview => {
                let text = self.inner.source_buffer.text(
                    &self.inner.source_buffer.start_iter(),
                    &self.inner.source_buffer.end_iter(),
                    false,
                );
                self.inner.preview.render(&text);
                self.inner.stack.set_visible_child_name("preview");
            }
        }
        let _ = state; // reserved: future per-note view-mode memory
    }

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
            let mut ws = state.workspace.borrow_mut();
            if let Ok(note) = ws.note_mut(note_id) {
                note.rename(entry.text().to_string());
                let updated = note.clone();
                drop(ws);
                let _ = state.store.save_note(&updated);
                this.notify_saved();
            }
        });
    }

    /// Debounced autosave: every buffer change resets a `glib::timeout_add_local`
    /// timer; only the *last* keystroke in a burst actually fires the save
    /// (see `AUTOSAVE_DEBOUNCE_MS`). `glib::SourceId` is `!Send`/tied to
    /// the default main context, which is fine — everything in
    /// `aletheia-ui` runs on the GTK main thread.
    fn wire_autosave(&self, state: &SharedState) {
        let state = state.clone();
        let this = self.clone();
        self.inner.source_buffer.connect_changed(move |_| {
            if this.inner.suppress_change_handler.get() {
                return;
            }
            if let Some(src) = this.inner.autosave_source.borrow_mut().take() {
                src.remove();
            }
            let state = state.clone();
            let this2 = this.clone();
            let id = glib::timeout_add_local(
                std::time::Duration::from_millis(AUTOSAVE_DEBOUNCE_MS as u64),
                move || {
                    this2.flush_pending_autosave(&state);
                    glib::ControlFlow::Break
                },
            );
            *this.inner.autosave_source.borrow_mut() = Some(id);
        });
    }

    /// Immediately persist the current buffer contents, bypassing the
    /// debounce timer. Called both by the debounce timer itself and by
    /// `load_note`/window-close so switching notes or quitting never loses
    /// the last few hundred milliseconds of typing.
    pub fn flush_pending_autosave(&self, state: &SharedState) {
        // Only write if an edit is actually pending. Without this check,
        // merely *opening* notes (which now starts in read-only view mode)
        // would re-save the previous note and bump its `updated_at`,
        // constantly reshuffling the note list.
        let had_pending = match self.inner.autosave_source.borrow_mut().take() {
            Some(src) => {
                src.remove();
                true
            }
            None => false,
        };
        if !had_pending {
            return;
        }
        let Some(_note_id) = *self.inner.current_note.borrow() else {
            return;
        };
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
            self.inner.preview.render(&text);
        }
        self.notify_saved();
    }

    fn notify_saved(&self) {
        if let Some(f) = self.inner.on_saved.borrow().as_ref() {
            f();
        }
    }

    /// Wires each toolbar button to a source-buffer mutation. All of
    /// these are intentionally simple, predictable text transforms (wrap
    /// selection in delimiters, or insert a snippet at the cursor) rather
    /// than trying to be "smart" about e.g. toggling existing formatting
    /// off — see HANDOFF.md for "smart toggle" as a nice-to-have
    /// follow-up once the basics are confirmed working end-to-end.
    fn wire_toolbar(&self, state: &SharedState) {
        let wrap = |this: &Self, prefix: &'static str, suffix: &'static str| {
            let this = this.clone();
            move || this.wrap_selection(prefix, suffix)
        };
        let line_prefix = |this: &Self, prefix: &'static str| {
            let this = this.clone();
            move || this.prefix_current_line(prefix)
        };

        self.inner
            .toolbar
            .connect(Action::Bold, wrap(self, "**", "**"));
        self.inner
            .toolbar
            .connect(Action::Italic, wrap(self, "*", "*"));
        self.inner
            .toolbar
            .connect(Action::Underline, wrap(self, "<u>", "</u>"));
        self.inner
            .toolbar
            .connect(Action::Strikethrough, wrap(self, "~~", "~~"));
        self.inner
            .toolbar
            .connect(Action::Highlight, wrap(self, "==", "=="));
        self.inner
            .toolbar
            .connect(Action::Code, wrap(self, "`", "`"));
        self.inner
            .toolbar
            .connect(Action::Link, wrap(self, "[", "](url)"));

        self.inner
            .toolbar
            .connect(Action::Heading, line_prefix(self, "# "));
        self.inner
            .toolbar
            .connect(Action::ListBullet, line_prefix(self, "- "));
        self.inner
            .toolbar
            .connect(Action::ListOrdered, line_prefix(self, "1. "));
        self.inner
            .toolbar
            .connect(Action::ListTask, line_prefix(self, "- [ ] "));
        self.inner.toolbar.connect(Action::Divider, {
            let this = self.clone();
            move || this.insert_at_cursor("\n\n---\n\n")
        });
        self.inner.toolbar.connect(Action::CodeBlock, {
            let this = self.clone();
            move || this.insert_at_cursor("\n```\n\n```\n")
        });
        self.inner.toolbar.connect(Action::Table, {
            let this = self.clone();
            move || this.insert_at_cursor("\n| Column A | Column B |\n| --- | --- |\n| | |\n")
        });

        self.inner.toolbar.connect(Action::Undo, {
            let buf = self.inner.source_buffer.clone();
            move || {
                if buf.can_undo() {
                    buf.undo();
                }
            }
        });
        self.inner.toolbar.connect(Action::Redo, {
            let buf = self.inner.source_buffer.clone();
            move || {
                if buf.can_redo() {
                    buf.redo();
                }
            }
        });

        let _ = state;
    }

    fn wrap_selection(&self, prefix: &str, suffix: &str) {
        let buf = &self.inner.source_buffer;
        if let Some((start, end)) = buf.selection_bounds() {
            let selected = buf.text(&start, &end, false);
            let replacement = format!("{prefix}{selected}{suffix}");
            let mut start = start;
            let mut end = end;
            buf.delete(&mut start, &mut end);
            buf.insert(&mut start, &replacement);
        } else {
            self.insert_at_cursor(&format!("{prefix}{suffix}"));
        }
    }

    fn insert_at_cursor(&self, text: &str) {
        let buf = &self.inner.source_buffer;
        let mut iter = buf.iter_at_mark(&buf.get_insert());
        buf.insert(&mut iter, text);
    }

    fn prefix_current_line(&self, prefix: &str) {
        let buf = &self.inner.source_buffer;
        let mut iter = buf.iter_at_mark(&buf.get_insert());
        iter.set_line_offset(0);
        buf.insert(&mut iter, prefix);
    }
}

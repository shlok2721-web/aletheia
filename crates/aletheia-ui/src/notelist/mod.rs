//! The middle column: a header (`Gen` + sort/view/add icons in the
//! reference screenshot) followed by the scrollable list of notes in the
//! currently-selected notebook (or every note, for "All Notes").
//!
//! Like [`crate::sidebar::NotebookTree`], this rebuilds its row widgets
//! from scratch on every relevant change rather than using a
//! `gio::ListModel` + `gtk::ListView`/`gtk::ColumnView`. Same tradeoff,
//! same escape hatch if note counts ever get large enough to matter (see
//! that module's doc comment) — worth revisiting together since they'd
//! likely switch to the model-based approach at the same time.

use crate::config::MIN_NOTELIST_WIDTH;
use crate::state::SharedState;
use crate::widgets::IconButton;
use aletheia_core::{Note, NoteId, NotebookId};
use aletheia_icons::IconName;
use chrono::{DateTime, Utc};
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Label, Orientation, ScrolledWindow};
use std::cell::RefCell;
use std::rc::Rc;

struct Inner {
    widget: GtkBox,
    header_title: Label,
    list_box: GtkBox,
    on_select: RefCell<Option<Box<dyn Fn(NoteId)>>>,
    on_created: RefCell<Option<Box<dyn Fn(NoteId)>>>,
    current_notebook: RefCell<Option<NotebookId>>,
}

#[derive(Clone)]
pub struct NoteList {
    inner: Rc<Inner>,
    /// `<` button at the left of the header; `AppWindow` connects it to
    /// collapse the whole note-list pane.
    pub collapse_button: IconButton,
}

impl NoteList {
    pub fn new(state: &SharedState) -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 0);
        widget.add_css_class("al-note-list-panel");
        // Minimum only: the real width comes from the draggable pane handle
        // and is persisted in `ui.conf` (see `AppWindow`).
        widget.set_width_request(MIN_NOTELIST_WIDTH);

        let header = GtkBox::new(Orientation::Horizontal, 6);
        header.add_css_class("al-note-list-header");
        let collapse_btn = IconButton::with_size(IconName::ChevronLeft, 14);
        collapse_btn.set_tooltip("Collapse notes list (Ctrl+2)");
        header.append(&collapse_btn.widget);
        let header_title = Label::builder()
            .label("All Notes")
            .halign(Align::Start)
            .hexpand(true)
            .css_classes(["al-note-list-title"])
            .build();
        header_title.set_ellipsize(pango::EllipsizeMode::End);
        header.append(&header_title);
        let sort_btn = IconButton::with_size(IconName::SortLeft, 14);
        sort_btn.set_tooltip("Sort order");
        let outline_btn = IconButton::with_size(IconName::OutlineList, 14);
        outline_btn.set_tooltip("List density");
        let add_btn = IconButton::with_size(IconName::Plus, 14);
        add_btn.set_tooltip("New note");
        header.append(&sort_btn.widget);
        header.append(&outline_btn.widget);
        header.append(&add_btn.widget);
        widget.append(&header);

        let list_box = GtkBox::new(Orientation::Vertical, 0);
        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list_box)
            .build();
        widget.append(&scroller);

        let this = Self {
            inner: Rc::new(Inner {
                widget,
                header_title,
                list_box,
                on_select: RefCell::new(None),
                on_created: RefCell::new(None),
                current_notebook: RefCell::new(None),
            }),
            collapse_button: collapse_btn,
        };

        {
            let state = state.clone();
            let this2 = this.clone();
            add_btn.connect_clicked(move |_| {
                let parent = *this2.inner.current_notebook.borrow();
                let note = Note::new("Untitled", parent);
                {
                    let mut ws = state.workspace.borrow_mut();
                    ws.insert_note(note.clone());
                }
                let _ = state.store.save_note(&note);
                this2.rebuild(&state);
                // A brand-new note opens straight in edit mode; the window
                // handles that via `connect_note_created`.
                this2.emit_created(note.id);
            });
        }

        this
    }

    pub fn widget(&self) -> &GtkBox {
        &self.inner.widget
    }

    pub fn connect_note_selected(&self, f: impl Fn(NoteId) + 'static) {
        *self.inner.on_select.borrow_mut() = Some(Box::new(f));
    }

    /// Fired when the header's `+` button creates a note (as opposed to
    /// the user clicking an existing row). New notes open in edit mode.
    pub fn connect_note_created(&self, f: impl Fn(NoteId) + 'static) {
        *self.inner.on_created.borrow_mut() = Some(Box::new(f));
    }

    fn emit_created(&self, id: NoteId) {
        if let Some(f) = self.inner.on_created.borrow().as_ref() {
            f(id);
        }
    }

    fn emit_selected(&self, id: NoteId) {
        if let Some(f) = self.inner.on_select.borrow().as_ref() {
            f(id);
        }
    }

    /// Switch which notebook's notes are displayed (`None` = all notes)
    /// and rebuild the row list.
    pub fn set_notebook(&self, notebook_id: Option<NotebookId>, state: &SharedState) {
        *self.inner.current_notebook.borrow_mut() = notebook_id;
        let title = match notebook_id {
            None => "All Notes".to_string(),
            Some(id) => state
                .workspace
                .borrow()
                .notebook(id)
                .map(|n| n.name.clone())
                .unwrap_or_else(|_| "Notes".to_string()),
        };
        self.inner.header_title.set_label(&title);
        self.rebuild(state);
    }

    /// Re-render the row list for whatever notebook is currently selected,
    /// without changing the header title. Call this after any note
    /// create/edit/delete/move.
    pub fn rebuild(&self, state: &SharedState) {
        while let Some(child) = self.inner.list_box.first_child() {
            self.inner.list_box.remove(&child);
        }
        let notebook_id = *self.inner.current_notebook.borrow();
        let ws = state.workspace.borrow();
        let mut notes: Vec<&Note> = match notebook_id {
            None => ws.all_notes().collect(),
            // Folders list their whole subtree; notebooks only their own notes.
            Some(id) => match ws.notebook(id) {
                Ok(nb) if nb.is_folder() => ws.notes_in_subtree(id).collect(),
                _ => ws.notes_in(Some(id)).collect(),
            },
        };
        // Pinned first, then most-recently-updated.
        notes.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(b.updated_at.cmp(&a.updated_at))
        });

        let selected = *state.selected_note.borrow();
        for note in notes {
            self.inner
                .list_box
                .append(&self.build_row(note, selected == Some(note.id)));
        }
    }

    fn build_row(&self, note: &Note, is_selected: bool) -> GtkBox {
        let row = GtkBox::new(Orientation::Vertical, 2);
        row.add_css_class("al-note-row");
        if is_selected {
            row.add_css_class("selected");
        }

        let top = GtkBox::new(Orientation::Horizontal, 6);
        let title = Label::builder()
            .label(if note.title.is_empty() {
                "Untitled"
            } else {
                &note.title
            })
            .halign(Align::Start)
            .hexpand(true)
            .css_classes(["al-note-row-title"])
            .build();
        title.set_ellipsize(pango::EllipsizeMode::End);
        top.append(&title);
        let time = Label::builder()
            .label(relative_time(note.updated_at))
            .css_classes(["al-note-row-time"])
            .build();
        top.append(&time);
        row.append(&top);

        let click = gtk::GestureClick::new();
        let this = self.clone();
        let id = note.id;
        click.connect_pressed(move |_, _, _, _| {
            this.emit_selected(id);
        });
        row.add_controller(click);

        row
    }
}

/// Humanizes a timestamp relative to "now", matching the reference
/// screenshot's `4d ago` / `6d ago` / `just now` / absolute-date-ish
/// styles. Kept deliberately simple (no i18n pluralization library) —
/// revisit with `chrono-humanize` or similar if/when the app gets
/// localized (tracked in HANDOFF.md's open questions).
fn relative_time(ts: DateTime<Utc>) -> String {
    let delta = Utc::now().signed_duration_since(ts);
    if delta.num_seconds() < 60 {
        "just now".to_string()
    } else if delta.num_minutes() < 60 {
        format!("{}m ago", delta.num_minutes())
    } else if delta.num_hours() < 24 {
        format!("{}h ago", delta.num_hours())
    } else if delta.num_days() < 7 {
        format!("{}d ago", delta.num_days())
    } else if delta.num_days() < 30 {
        format!("{}w ago", delta.num_days() / 7)
    } else {
        ts.format("%b %-d").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn relative_time_buckets() {
        let now = Utc::now();
        assert_eq!(relative_time(now), "just now");
        assert_eq!(relative_time(now - Duration::days(4)), "4d ago");
        assert_eq!(relative_time(now - Duration::hours(6)), "6h ago");
    }
}

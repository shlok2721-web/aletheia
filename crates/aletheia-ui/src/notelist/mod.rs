//! The middle column: a header (title, note count and sort / search / add
//! buttons) followed by the scrollable list of notes for whatever is
//! selected — a notebook, a folder's whole subtree, a tag, "Quick Access"
//! (notes explicitly pinned by the user), or full-text search results.
//!
//! Like [`crate::sidebar::NotebookTree`], this rebuilds its row widgets
//! from scratch on every relevant change rather than using a
//! `gio::ListModel` + `gtk::ListView`; that is plenty fast at notes-app
//! scale and far simpler to keep correct.

use crate::config::MIN_NOTELIST_WIDTH;
use crate::state::SharedState;
use crate::widgets::{danger_menu_item, menu_heading, menu_item, menu_separator, IconButton};
use aletheia_core::{Note, NoteId, NotebookId, Workspace};
use aletheia_icons::{IconName, IconVariant};
use chrono::{DateTime, Utc};
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Label, Orientation, ScrolledWindow};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Guard against a corrupt database containing a notebook cycle.
const MAX_TREE_DEPTH: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Updated,
    Created,
    Title,
}

impl SortMode {
    fn next(self) -> Self {
        match self {
            SortMode::Updated => SortMode::Created,
            SortMode::Created => SortMode::Title,
            SortMode::Title => SortMode::Updated,
        }
    }
    fn label(self) -> &'static str {
        match self {
            SortMode::Updated => "recently updated",
            SortMode::Created => "newest first",
            SortMode::Title => "title A–Z",
        }
    }
}

struct Inner {
    state: SharedState,
    widget: GtkBox,
    header_title: Label,
    header_sub: Label,
    search_row: GtkBox,
    search_entry: gtk::SearchEntry,
    list_box: GtkBox,
    sort_btn: IconButton,
    context_menu: gtk::Popover,
    on_select: RefCell<Option<Box<dyn Fn(NoteId)>>>,
    on_created: RefCell<Option<Box<dyn Fn(NoteId)>>>,
    on_changed: RefCell<Option<Box<dyn Fn()>>>,
    on_delete: RefCell<Option<Box<dyn Fn(NoteId)>>>,
    current_notebook: RefCell<Option<NotebookId>>,
    query: RefCell<String>,
    sort: Cell<SortMode>,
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

        // --- header ---------------------------------------------------
        let header = GtkBox::new(Orientation::Horizontal, 6);
        header.add_css_class("al-note-list-header");
        let collapse_btn = IconButton::with_size(IconName::ChevronLeft, 14);
        collapse_btn.set_tooltip("Collapse notes list (Ctrl+2)");
        header.append(&collapse_btn.widget);

        let titles = GtkBox::new(Orientation::Vertical, 0);
        titles.set_hexpand(true);
        let header_title = Label::builder()
            .label("Quick Access")
            .halign(Align::Start)
            .css_classes(["al-note-list-title"])
            .build();
        header_title.set_ellipsize(pango::EllipsizeMode::End);
        let header_sub = Label::builder()
            .halign(Align::Start)
            .css_classes(["al-note-list-sub"])
            .build();
        header_sub.set_ellipsize(pango::EllipsizeMode::End);
        titles.append(&header_title);
        titles.append(&header_sub);
        header.append(&titles);

        let search_btn = IconButton::with_size(IconName::Search, 14);
        search_btn.set_tooltip("Search all notes (Ctrl+Shift+F)");
        let sort_btn = IconButton::with_size(IconName::SortLeft, 14);
        sort_btn.set_tooltip("Sorted by recently updated — click to change");
        let add_btn = IconButton::with_size(IconName::Plus, 14);
        add_btn.set_tooltip("New note (Ctrl+N)");
        header.append(&search_btn.widget);
        header.append(&sort_btn.widget);
        header.append(&add_btn.widget);
        widget.append(&header);

        // --- search row (hidden until requested) -------------------------
        let search_row = GtkBox::new(Orientation::Horizontal, 0);
        search_row.add_css_class("al-note-search-row");
        let search_entry = gtk::SearchEntry::new();
        search_entry.set_hexpand(true);
        search_entry.set_placeholder_text(Some("Search all notes…"));
        search_entry.add_css_class("al-search-entry");
        search_row.append(&search_entry);
        search_row.set_visible(false);
        widget.append(&search_row);

        // --- list --------------------------------------------------------
        let list_box = GtkBox::new(Orientation::Vertical, 0);
        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list_box)
            .build();
        widget.append(&scroller);

        // --- context menu (rebuilt per click) -------------------------------
        let context_menu = gtk::Popover::new();
        context_menu.set_has_arrow(false);
        context_menu.set_halign(Align::Start);
        context_menu.add_css_class("al-context-menu");
        context_menu.set_parent(&widget);
        {
            let popover = context_menu.clone();
            widget.connect_destroy(move |_| popover.unparent());
        }

        let this = Self {
            inner: Rc::new(Inner {
                state: state.clone(),
                widget,
                header_title,
                header_sub,
                search_row,
                search_entry,
                list_box,
                sort_btn: sort_btn.clone(),
                context_menu,
                on_select: RefCell::new(None),
                on_created: RefCell::new(None),
                on_changed: RefCell::new(None),
                on_delete: RefCell::new(None),
                current_notebook: RefCell::new(None),
                query: RefCell::new(String::new()),
                sort: Cell::new(SortMode::Updated),
            }),
            collapse_button: collapse_btn,
        };

        {
            let state = state.clone();
            let this2 = this.clone();
            add_btn.connect_clicked(move |_| {
                let parent = *this2.inner.current_notebook.borrow();
                let note = Note::new("Untitled", parent);
                state.workspace.borrow_mut().insert_note(note.clone());
                if let Err(e) = state.store.save_note(&note) {
                    log::error!("failed to save new note: {e}");
                }
                this2.close_search();
                this2.rebuild(&state);
                // A brand-new note opens straight in edit mode; the window
                // handles that via `connect_note_created`.
                this2.emit_created(note.id);
            });
        }
        {
            let this2 = this.clone();
            search_btn.connect_clicked(move |_| this2.toggle_search());
        }
        {
            let this2 = this.clone();
            let state = state.clone();
            sort_btn.connect_clicked(move |b| {
                let next = this2.inner.sort.get().next();
                this2.inner.sort.set(next);
                b.set_tooltip_text(Some(&format!(
                    "Sorted by {} — click to change",
                    next.label()
                )));
                this2.rebuild(&state);
            });
        }
        {
            let this2 = this.clone();
            let state = state.clone();
            this.inner
                .search_entry
                .connect_search_changed(move |entry| {
                    let text = entry.text().to_string();
                    if *this2.inner.query.borrow() == text {
                        return;
                    }
                    *this2.inner.query.borrow_mut() = text;
                    this2.rebuild(&state);
                });
        }
        {
            let this2 = this.clone();
            let state = state.clone();
            this.inner.search_entry.connect_stop_search(move |_| {
                this2.close_search();
                this2.rebuild(&state);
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

    /// Fired after pin / favourite / move so the window can refresh the
    /// other panels.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        *self.inner.on_changed.borrow_mut() = Some(Box::new(f));
    }

    /// Fired when the user picks "Delete note…" (the window confirms and
    /// performs the delete).
    pub fn connect_delete_requested(&self, f: impl Fn(NoteId) + 'static) {
        *self.inner.on_delete.borrow_mut() = Some(Box::new(f));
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

    fn emit_changed(&self) {
        if let Some(f) = self.inner.on_changed.borrow().as_ref() {
            f();
        }
    }

    fn emit_delete(&self, id: NoteId) {
        if let Some(f) = self.inner.on_delete.borrow().as_ref() {
            f(id);
        }
    }

    // --- search ----------------------------------------------------------

    /// Show the search field and put the caret in it.
    pub fn focus_search(&self) {
        self.inner.search_row.set_visible(true);
        self.inner.search_entry.grab_focus();
    }

    fn toggle_search(&self) {
        if self.inner.search_row.is_visible() {
            self.close_search();
            self.rebuild(&self.inner.state);
        } else {
            self.focus_search();
        }
    }

    /// Hide the search field and forget the query (does not rebuild).
    fn close_search(&self) {
        self.inner.query.borrow_mut().clear();
        self.inner.search_entry.set_text("");
        self.inner.search_row.set_visible(false);
    }

    // --- content -------------------------------------------------------

    /// Switch which notebook's notes are displayed (`None` = all notes)
    /// and rebuild the row list.
    pub fn set_notebook(&self, notebook_id: Option<NotebookId>, state: &SharedState) {
        *self.inner.current_notebook.borrow_mut() = notebook_id;
        self.close_search();
        self.rebuild(state);
    }

    /// Re-render the header and row list for whatever is currently
    /// selected. Call after any note create/edit/delete/move.
    pub fn rebuild(&self, state: &SharedState) {
        while let Some(child) = self.inner.list_box.first_child() {
            self.inner.list_box.remove(&child);
        }
        let notebook_id = *self.inner.current_notebook.borrow();
        let tag = *state.selected_tag.borrow();
        let query = self.inner.query.borrow().trim().to_string();
        let searching = !query.is_empty();
        let ws = state.workspace.borrow();

        let notes: Vec<&Note> = if searching {
            // Full-text search across everything, best match first.
            match state.store.search(&query, 200) {
                Ok(hits) => hits
                    .iter()
                    .filter_map(|h| ws.note(h.note_id).ok())
                    .collect(),
                Err(e) => {
                    log::warn!("search failed: {e}");
                    Vec::new()
                }
            }
        } else {
            let mut v: Vec<&Note> = if let Some(tag_id) = tag {
                ws.notes_with_tag(tag_id).collect()
            } else {
                match notebook_id {
                    // "Quick Access": only notes explicitly pinned, not
                    // every note — see `Workspace::pinned_notes`.
                    None => ws.pinned_notes().collect(),
                    // Folders list their whole subtree; notebooks only their own.
                    Some(id) => match ws.notebook(id) {
                        Ok(nb) if nb.is_folder() => ws.notes_in_subtree(id).collect(),
                        _ => ws.notes_in(Some(id)).collect(),
                    },
                }
            };
            let sort = self.inner.sort.get();
            // Pinned first, then by the chosen order.
            v.sort_by(|a, b| {
                b.pinned.cmp(&a.pinned).then_with(|| match sort {
                    SortMode::Updated => b.updated_at.cmp(&a.updated_at),
                    SortMode::Created => b.created_at.cmp(&a.created_at),
                    SortMode::Title => a
                        .title
                        .to_lowercase()
                        .cmp(&b.title.to_lowercase())
                        .then(b.updated_at.cmp(&a.updated_at)),
                })
            });
            v
        };

        // --- header text ---------------------------------------------------
        let title = if searching {
            "Search".to_string()
        } else if let Some(tag_id) = tag {
            ws.tag(tag_id)
                .map(|t| format!("#{}", t.name))
                .unwrap_or_else(|_| "Tag".to_string())
        } else {
            match notebook_id {
                None => "Quick Access".to_string(),
                Some(id) => ws
                    .notebook(id)
                    .map(|n| n.name.clone())
                    .unwrap_or_else(|_| "Notes".to_string()),
            }
        };
        self.inner.header_title.set_label(&title);
        let n = notes.len();
        let noun = if n == 1 { "note" } else { "notes" };
        let sub = if searching {
            format!("{n} result{} for “{query}”", if n == 1 { "" } else { "s" })
        } else {
            format!("{n} {noun} · {}", self.inner.sort.get().label())
        };
        self.inner.header_sub.set_label(&sub);

        // --- rows --------------------------------------------------------
        let selected = *state.selected_note.borrow();
        if notes.is_empty() {
            let text = if searching {
                "No notes match your search."
            } else {
                "No notes here yet.\nPress + to write one."
            };
            let empty = Label::builder()
                .label(text)
                .justify(gtk::Justification::Center)
                .css_classes(["al-empty-hint"])
                .vexpand(true)
                .valign(Align::Center)
                .build();
            self.inner.list_box.append(&empty);
        }
        for note in notes {
            self.inner
                .list_box
                .append(&self.build_row(note, selected == Some(note.id), &ws));
        }
    }

    fn build_row(&self, note: &Note, is_selected: bool, ws: &Workspace) -> GtkBox {
        let compact = self.inner.state.ui.borrow().notelist_compact;
        let row = GtkBox::new(Orientation::Vertical, if compact { 0 } else { 3 });
        row.add_css_class("al-note-row");
        if is_selected {
            row.add_css_class("selected");
        }
        if compact {
            row.add_css_class("compact");
        }

        let top = GtkBox::new(Orientation::Horizontal, 6);
        if note.pinned {
            top.append(&small_icon(IconName::Pin));
        }
        let title = Label::builder()
            .label(if note.title.trim().is_empty() {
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
        if note.favorite {
            top.append(&small_icon(IconName::Star));
        }
        let time = Label::builder()
            .label(relative_time(note.updated_at))
            .css_classes(["al-note-row-time"])
            .build();
        top.append(&time);
        row.append(&top);

        let preview = if compact {
            String::new()
        } else {
            note.preview(90)
        };
        if !preview.is_empty() {
            let p = Label::builder()
                .label(preview)
                .halign(Align::Start)
                .xalign(0.0)
                .css_classes(["al-note-row-preview"])
                .build();
            p.set_ellipsize(pango::EllipsizeMode::End);
            row.append(&p);
        }

        // Tags + notebook as one muted meta line.
        let mut meta: Vec<String> = Vec::new();
        if let Some(nb) = note.notebook_id.and_then(|id| ws.notebook(id).ok()) {
            meta.push(nb.name.clone());
        }
        for tag_id in &note.tags {
            if let Ok(t) = ws.tag(*tag_id) {
                meta.push(format!("#{}", t.name));
            }
        }
        if !meta.is_empty() && !compact {
            let m = Label::builder()
                .label(meta.join("  "))
                .halign(Align::Start)
                .css_classes(["al-note-row-meta"])
                .build();
            m.set_ellipsize(pango::EllipsizeMode::End);
            row.append(&m);
        }

        let id = note.id;

        // Left click: open. Deferred to an idle callback so the row isn't
        // destroyed (by the list rebuild the selection triggers) while its
        // own click handler is still running.
        let click = gtk::GestureClick::new();
        click.set_button(1);
        let this = self.clone();
        click.connect_pressed(move |_, _, _, _| {
            let this = this.clone();
            glib::idle_add_local_once(move || this.emit_selected(id));
        });
        row.add_controller(click);

        // Right click: context menu.
        let right = gtk::GestureClick::new();
        right.set_button(3);
        let this = self.clone();
        let row_for_menu = row.clone();
        right.connect_pressed(move |_, _, x, y| {
            this.open_context_menu(id, &row_for_menu, x, y);
        });
        row.add_controller(right);

        row
    }

    fn open_context_menu(&self, id: NoteId, row: &GtkBox, x: f64, y: f64) {
        let state = self.inner.state.clone();
        let (pinned, favorite, current_nb) = {
            let ws = state.workspace.borrow();
            match ws.note(id) {
                Ok(n) => (n.pinned, n.favorite, n.notebook_id),
                Err(_) => return,
            }
        };
        let popover = self.inner.context_menu.clone();
        let menu = GtkBox::new(Orientation::Vertical, 0);

        let pin = menu_item(if pinned { "Unpin" } else { "Pin to top" });
        {
            let this = self.clone();
            let state = state.clone();
            let popover = popover.clone();
            pin.connect_clicked(move |_| {
                popover.popdown();
                state.toggle_pinned(id);
                this.emit_changed();
            });
        }
        menu.append(&pin);

        let fav = menu_item(if favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        });
        {
            let this = self.clone();
            let state = state.clone();
            let popover = popover.clone();
            fav.connect_clicked(move |_| {
                popover.popdown();
                state.toggle_favorite(id);
                this.emit_changed();
            });
        }
        menu.append(&fav);

        // "Move to" list: Unfiled + every notebook, indented by depth.
        menu.append(&menu_separator());
        menu.append(&menu_heading("MOVE TO"));
        let targets = GtkBox::new(Orientation::Vertical, 0);
        let mut entries: Vec<(Option<NotebookId>, String)> = vec![(None, "Unfiled".to_string())];
        {
            let ws = state.workspace.borrow();
            flatten_notebooks(&ws, None, 0, &mut entries);
        }
        for (target, label) in entries {
            let item = menu_item(&label);
            if target == current_nb {
                item.set_sensitive(false);
            }
            let this = self.clone();
            let state = state.clone();
            let popover = popover.clone();
            item.connect_clicked(move |_| {
                popover.popdown();
                state.move_note(id, target);
                this.emit_changed();
            });
            targets.append(&item);
        }
        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(180)
            .child(&targets)
            .build();
        menu.append(&scroller);

        menu.append(&menu_separator());
        let delete = danger_menu_item("Delete note…");
        {
            let this = self.clone();
            let popover = popover.clone();
            delete.connect_clicked(move |_| {
                popover.popdown();
                this.emit_delete(id);
            });
        }
        menu.append(&delete);

        popover.set_child(Some(&menu));
        let Some(point) = row.compute_point(
            &self.inner.widget,
            &gtk::graphene::Point::new(x as f32, y as f32),
        ) else {
            return;
        };
        popover.set_pointing_to(Some(&gdk::Rectangle::new(
            point.x() as i32,
            point.y() as i32,
            1,
            1,
        )));
        popover.popup();
    }
}

fn small_icon(icon: IconName) -> gtk::Image {
    let img = gtk::Image::from_resource(&icon.resource_path(IconVariant::Accent));
    img.set_pixel_size(11);
    img.set_valign(Align::Center);
    img
}

fn flatten_notebooks(
    ws: &Workspace,
    parent: Option<NotebookId>,
    depth: usize,
    out: &mut Vec<(Option<NotebookId>, String)>,
) {
    if depth >= MAX_TREE_DEPTH {
        return;
    }
    for nb in ws.child_notebooks(parent) {
        let pad = "    ".repeat(depth);
        out.push((Some(nb.id), format!("{pad}{}", nb.name)));
        flatten_notebooks(ws, Some(nb.id), depth + 1, out);
    }
}

/// Humanizes a timestamp relative to "now": `just now`, `5m ago`,
/// `3h ago`, `4d ago`, `2w ago`, then an absolute `Mar 4`.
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

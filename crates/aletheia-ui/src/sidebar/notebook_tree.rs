//! [`NotebookTree`] — the recursive, expandable list of notebooks in the
//! sidebar (the `Gen` / `GS-I > Arts` / `NCERT > Arts / Geography > ... /
//! History > ...` tree in the reference screenshot), plus the "Quick
//! Access" pseudo-entry at the top (notes explicitly pinned by the user).
//!
//! ## Implementation approach: rebuild-the-whole-tree-on-change
//! Instead of a `GtkTreeListModel` + `GtkListView` (the "proper" GTK4 way
//! to show a lazily-expanded tree efficiently), this builds the entire
//! visible row hierarchy as plain nested `gtk::Box`es every time something
//! changes (a notebook is renamed, expanded/collapsed, a note count
//! changes, ...). For the tree sizes a notes app actually has (tens to
//! low hundreds of notebooks, not tens of thousands), rebuilding from
//! scratch is well under a millisecond and dramatically simpler to get
//! right than wiring up `gio::ListModel`/`gtk::TreeListRow` plumbing. If
//! this ever needs to scale further, swap this module's internals for a
//! `TreeListModel`-backed `ListView` — the public API (`NotebookTree::new`,
//! `rebuild`, `connect_selected`) is written so that swap wouldn't need to
//! change any caller in `sidebar/mod.rs`.
//!
//! ## Creating nested notebooks / folders
//! Right-click any row for a context menu: *New notebook inside*, *New
//! folder inside*, *Rename…*, *Delete…*. (The sidebar's header `+` button
//! creates top-level entries.) Entries can be nested to any depth; a
//! [`NotebookKind::Folder`] additionally lists the notes of its whole
//! subtree. Parents are auto-expanded so the new child is visible.

use crate::state::SharedState;
use crate::widgets::{confirm, prompt_text};
use aletheia_core::{NoteId, Notebook, NotebookId, NotebookKind};
use aletheia_icons::{IconName, IconVariant};
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, GestureClick, Label, Orientation};
use std::cell::RefCell;
use std::rc::Rc;

/// Maximum nesting level drawn in the sidebar.
const MAX_TREE_DEPTH: usize = 32;

struct Inner {
    state: SharedState,
    /// Outer container (what the sidebar puts in its scroller). Holds
    /// `rows` plus the context-menu popover; the popover must NOT live in
    /// `rows`, because `rebuild` removes every child of `rows`.
    widget: GtkBox,
    rows: GtkBox,
    context_menu: gtk::Popover,
    rename_button: gtk::Button,
    delete_button: gtk::Button,
    /// Row the context menu was opened on (`None` = the "Quick Access" row).
    context_target: RefCell<Option<NotebookId>>,
    on_select: RefCell<Option<NotebookSelectHandler>>,
    /// Fired after a structural change (create / rename / delete) so the
    /// rest of the window can refresh titles and lists.
    on_changed: RefCell<Option<Box<dyn Fn()>>>,
}

type NotebookSelectHandler = Box<dyn Fn(Option<NotebookId>)>;

#[derive(Clone)]
pub struct NotebookTree {
    inner: Rc<Inner>,
}

fn menu_button(label: &str) -> gtk::Button {
    let text = Label::builder().label(label).halign(Align::Start).build();
    gtk::Button::builder()
        .child(&text)
        .css_classes(["flat", "al-context-item"])
        .build()
}

impl NotebookTree {
    pub fn new(state: &SharedState) -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 0);
        widget.add_css_class("al-sidebar");
        let rows = GtkBox::new(Orientation::Vertical, 0);
        widget.append(&rows);

        // --- context menu ----------------------------------------------
        let context_menu = gtk::Popover::new();
        context_menu.set_has_arrow(false);
        context_menu.set_halign(Align::Start);
        context_menu.add_css_class("al-context-menu");
        context_menu.set_parent(&widget);
        {
            let popover = context_menu.clone();
            widget.connect_destroy(move |_| popover.unparent());
        }
        let menu_box = GtkBox::new(Orientation::Vertical, 0);
        let new_notebook = menu_button("New notebook inside");
        let new_folder = menu_button("New folder inside");
        let rename_button = menu_button("Rename…");
        let delete_button = menu_button("Delete…");
        for b in [&new_notebook, &new_folder, &rename_button, &delete_button] {
            menu_box.append(b);
        }
        context_menu.set_child(Some(&menu_box));

        let this = Self {
            inner: Rc::new(Inner {
                state: state.clone(),
                widget,
                rows,
                context_menu,
                rename_button,
                delete_button,
                context_target: RefCell::new(None),
                on_select: RefCell::new(None),
                on_changed: RefCell::new(None),
            }),
        };

        {
            let this = this.clone();
            new_notebook.connect_clicked(move |_| {
                this.inner.context_menu.popdown();
                let parent = *this.inner.context_target.borrow();
                this.create(NotebookKind::Notebook, parent);
            });
        }
        {
            let this = this.clone();
            new_folder.connect_clicked(move |_| {
                this.inner.context_menu.popdown();
                let parent = *this.inner.context_target.borrow();
                this.create(NotebookKind::Folder, parent);
            });
        }
        {
            let this = this.clone();
            this.clone().inner.rename_button.connect_clicked(move |_| {
                this.inner.context_menu.popdown();
                if let Some(id) = *this.inner.context_target.borrow() {
                    this.rename(id);
                }
            });
        }
        {
            let this = this.clone();
            this.clone().inner.delete_button.connect_clicked(move |_| {
                this.inner.context_menu.popdown();
                if let Some(id) = *this.inner.context_target.borrow() {
                    this.delete(id);
                }
            });
        }

        this
    }

    pub fn widget(&self) -> &GtkBox {
        &self.inner.widget
    }

    pub fn connect_selected(&self, f: impl Fn(Option<NotebookId>) + 'static) {
        *self.inner.on_select.borrow_mut() = Some(Box::new(f));
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        *self.inner.on_changed.borrow_mut() = Some(Box::new(f));
    }

    fn emit_selected(&self, id: Option<NotebookId>) {
        if let Some(f) = self.inner.on_select.borrow().as_ref() {
            f(id);
        }
    }

    /// Lets the sidebar report a non-notebook structural change (tag
    /// deleted) through the same "refresh everything" callback.
    pub fn emit_changed_public(&self) {
        self.emit_changed();
    }

    fn emit_changed(&self) {
        if let Some(f) = self.inner.on_changed.borrow().as_ref() {
            f();
        }
    }

    fn parent_window(&self) -> Option<gtk::Window> {
        self.inner
            .widget
            .root()
            .and_then(|r| r.downcast::<gtk::Window>().ok())
    }

    // --- structural edits ---------------------------------------------

    /// Prompt for a name, then create a notebook/folder under `parent`
    /// (`None` = top level), expand the parent, and select the new entry.
    pub fn create(&self, kind: NotebookKind, parent: Option<NotebookId>) {
        let (title, default_name) = match kind {
            NotebookKind::Notebook => ("New notebook", "New Notebook"),
            NotebookKind::Folder => ("New folder", "New Folder"),
        };
        let this = self.clone();
        prompt_text(
            self.parent_window().as_ref(),
            title,
            default_name,
            "Create",
            move |name| {
                let state = this.inner.state.clone();
                let notebook = match kind {
                    NotebookKind::Notebook => Notebook::new(name, parent),
                    NotebookKind::Folder => Notebook::new_folder(name, parent),
                };
                let id = notebook.id;
                let expanded_parent = {
                    let mut ws = state.workspace.borrow_mut();
                    let p = parent.and_then(|pid| {
                        ws.notebook_mut(pid).ok().map(|p| {
                            p.expanded = true;
                            p.clone()
                        })
                    });
                    ws.insert_notebook(notebook.clone());
                    p
                };
                if let Some(p) = expanded_parent {
                    let _ = state.store.save_notebook(&p);
                }
                if let Err(e) = state.store.save_notebook(&notebook) {
                    log::error!("failed to save notebook {id}: {e}");
                }
                this.rebuild(&state);
                this.emit_selected(Some(id));
                this.emit_changed();
            },
        );
    }

    fn rename(&self, id: NotebookId) {
        let state = self.inner.state.clone();
        let current = state
            .workspace
            .borrow()
            .notebook(id)
            .map(|n| n.name.clone())
            .unwrap_or_default();
        let this = self.clone();
        prompt_text(
            self.parent_window().as_ref(),
            "Rename",
            &current,
            "Rename",
            move |name| {
                let updated = {
                    let mut ws = state.workspace.borrow_mut();
                    ws.notebook_mut(id).ok().map(|nb| {
                        nb.name = name;
                        nb.clone()
                    })
                };
                if let Some(nb) = updated {
                    let _ = state.store.save_notebook(&nb);
                    this.rebuild(&state);
                    this.emit_changed();
                }
            },
        );
    }

    /// Deletes the entry and everything nested below it. Notes inside are
    /// **kept** and become unfiled — findable with search, or by pinning
    /// them into "Quick Access", but no longer filed under any notebook.
    fn delete(&self, id: NotebookId) {
        let state = self.inner.state.clone();
        let (name, nested) = {
            let ws = state.workspace.borrow();
            let name = ws.notebook(id).map(|n| n.name.clone()).unwrap_or_default();
            (name, ws.descendant_ids(id).len())
        };
        let detail = if nested > 0 {
            format!(
                "This also deletes the {nested} entries nested inside it. \
                 Notes are not deleted; they become unfiled (find them with search)."
            )
        } else {
            "Notes inside are not deleted; they become unfiled (find them with search).".to_string()
        };
        let this = self.clone();
        confirm(
            self.parent_window().as_ref(),
            &format!("Delete \"{name}\"?"),
            &detail,
            "Delete",
            move || {
                let mut ids = {
                    let ws = state.workspace.borrow();
                    ws.descendant_ids(id)
                };
                ids.push(id);
                {
                    let mut ws = state.workspace.borrow_mut();
                    let orphaned: Vec<NoteId> = ws
                        .all_notes()
                        .filter(|n| n.notebook_id.is_some_and(|nb| ids.contains(&nb)))
                        .map(|n| n.id)
                        .collect();
                    for note_id in orphaned {
                        if let Ok(note) = ws.note_mut(note_id) {
                            note.notebook_id = None;
                        }
                    }
                    for nb in &ids {
                        ws.remove_notebook(*nb);
                    }
                }
                // FK cascade removes the nested rows; notes get SET NULL.
                if let Err(e) = state.store.delete_notebook(id) {
                    log::error!("failed to delete notebook {id}: {e}");
                }
                let selected_gone = state
                    .selected_notebook
                    .borrow()
                    .is_some_and(|sel| ids.contains(&sel));
                this.rebuild(&state);
                if selected_gone {
                    this.emit_selected(None);
                }
                this.emit_changed();
            },
        );
    }

    // --- rendering -------------------------------------------------------

    /// Rebuild the entire tree from `state.workspace`. Call this after
    /// startup and after any mutation that could affect the tree's shape
    /// or labels (new/renamed/deleted notebook, expand/collapse toggle,
    /// a note moving in/out changing a count badge).
    pub fn rebuild(&self, state: &SharedState) {
        while let Some(child) = self.inner.rows.first_child() {
            self.inner.rows.remove(&child);
        }

        let ws = state.workspace.borrow();
        let selected = *state.selected_notebook.borrow();

        // "Quick Access" pseudo-entry (None): only notes explicitly pinned
        // by the user, not every note — see `Workspace::pinned_notes`.
        let total_notes = ws.pinned_notes().count();
        self.inner.rows.append(&self.build_row(
            "Quick Access",
            total_notes,
            0,
            None,
            false,
            false,
            None,
            selected.is_none(),
            state,
        ));

        self.append_children(None, 1, &ws, selected, state);
    }

    fn append_children(
        &self,
        parent: Option<NotebookId>,
        depth: usize,
        ws: &aletheia_core::Workspace,
        selected: Option<NotebookId>,
        state: &SharedState,
    ) {
        // A corrupt database could contain a notebook cycle; never recurse
        // without bound (that is a hard stack overflow, not a panic).
        if depth > MAX_TREE_DEPTH {
            return;
        }
        for notebook in ws.child_notebooks(parent) {
            let has_children = !ws.child_notebooks(Some(notebook.id)).is_empty();
            let count = ws.display_note_count(notebook.id);
            let row = self.build_row(
                &notebook.name,
                count,
                depth,
                Some(notebook.kind),
                has_children,
                notebook.expanded,
                Some(notebook.id),
                selected == Some(notebook.id),
                state,
            );
            self.inner.rows.append(&row);
            if notebook.expanded {
                self.append_children(Some(notebook.id), depth + 1, ws, selected, state);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_row(
        &self,
        name: &str,
        count: usize,
        depth: usize,
        kind: Option<NotebookKind>,
        has_children: bool,
        expanded: bool,
        id: Option<NotebookId>,
        is_selected: bool,
        state: &SharedState,
    ) -> GtkBox {
        let row = GtkBox::new(Orientation::Horizontal, 6);
        row.add_css_class("al-notebook-row");
        if is_selected {
            row.add_css_class("selected");
        }
        // Nesting is an inner spacer (not a margin) so the hover / selected
        // wash always spans the whole row. 6px of it is the box spacing.
        if depth > 0 {
            let indent = GtkBox::new(Orientation::Horizontal, 0);
            indent.set_size_request((depth as i32) * 16 - 6, 1);
            row.append(&indent);
        }

        if has_children {
            let chevron_icon = if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            let chevron =
                gtk::Image::from_resource(&chevron_icon.resource_path(IconVariant::Default));
            chevron.set_pixel_size(12);
            row.append(&chevron);

            if let Some(nb_id) = id {
                let click = GestureClick::new();
                click.set_button(1);
                let state = state.clone();
                let this = self.clone();
                click.connect_pressed(move |gesture, _, _, _| {
                    // Don't let the row's own "select" gesture also fire.
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    let updated = {
                        let mut ws = state.workspace.borrow_mut();
                        ws.notebook_mut(nb_id).ok().map(|nb| {
                            nb.expanded = !nb.expanded;
                            nb.clone()
                        })
                    };
                    if let Some(updated) = updated {
                        let _ = state.store.save_notebook(&updated);
                        // Rebuild after this handler returns: it destroys
                        // the very row the click came from.
                        let state = state.clone();
                        let this = this.clone();
                        glib::idle_add_local_once(move || this.rebuild(&state));
                    }
                });
                chevron.add_controller(click);
            }
        } else {
            let spacer = GtkBox::new(Orientation::Horizontal, 0);
            spacer.set_size_request(12, 1);
            row.append(&spacer);
        }

        if kind == Some(NotebookKind::Folder) {
            let icon = if expanded && has_children {
                IconName::FolderOpen
            } else {
                IconName::Folder
            };
            let image = gtk::Image::from_resource(&icon.resource_path(IconVariant::Default));
            image.set_pixel_size(14);
            row.append(&image);
        }

        let name_label = Label::builder()
            .label(name)
            .halign(Align::Start)
            .hexpand(true)
            .css_classes(["al-notebook-name"])
            .build();
        name_label.set_ellipsize(pango::EllipsizeMode::End);
        row.append(&name_label);

        if count > 0 {
            let count_label = Label::builder()
                .label(count.to_string())
                .css_classes(["al-notebook-count"])
                .build();
            row.append(&count_label);
        }

        // Left click: select.
        let click = GestureClick::new();
        click.set_button(1);
        let this = self.clone();
        click.connect_pressed(move |_, _, _, _| {
            let this = this.clone();
            glib::idle_add_local_once(move || this.emit_selected(id));
        });
        row.add_controller(click);

        // Right click: context menu.
        let right = GestureClick::new();
        right.set_button(3);
        let this = self.clone();
        let row_for_menu = row.clone();
        right.connect_pressed(move |_, _, x, y| {
            *this.inner.context_target.borrow_mut() = id;
            // "Quick Access" can't be renamed or deleted.
            this.inner.rename_button.set_visible(id.is_some());
            this.inner.delete_button.set_visible(id.is_some());
            let Some(point) = row_for_menu.compute_point(
                &this.inner.widget,
                &gtk::graphene::Point::new(x as f32, y as f32),
            ) else {
                return;
            };
            this.inner
                .context_menu
                .set_pointing_to(Some(&gdk::Rectangle::new(
                    point.x() as i32,
                    point.y() as i32,
                    1,
                    1,
                )));
            this.inner.context_menu.popup();
        });
        row.add_controller(right);

        row
    }
}

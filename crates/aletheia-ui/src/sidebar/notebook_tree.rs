//! [`NotebookTree`] — the recursive, expandable list of notebooks in the
//! sidebar (the `Gen` / `GS-I > Arts` / `NCERT > Arts / Geography > ... /
//! History > ...` tree in the reference screenshot), plus the "All Notes"
//! pseudo-entry at the top.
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

use crate::state::SharedState;
use aletheia_core::NotebookId;
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, GestureClick, Label, Orientation};
use std::cell::RefCell;
use std::rc::Rc;

struct Inner {
    widget: GtkBox,
    on_select: RefCell<Option<Box<dyn Fn(Option<NotebookId>)>>>,
}

#[derive(Clone)]
pub struct NotebookTree {
    inner: Rc<Inner>,
}

impl NotebookTree {
    pub fn new() -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 0);
        widget.add_css_class("al-sidebar");
        Self {
            inner: Rc::new(Inner {
                widget,
                on_select: RefCell::new(None),
            }),
        }
    }

    pub fn widget(&self) -> &GtkBox {
        &self.inner.widget
    }

    pub fn connect_selected(&self, f: impl Fn(Option<NotebookId>) + 'static) {
        *self.inner.on_select.borrow_mut() = Some(Box::new(f));
    }

    fn emit_selected(&self, id: Option<NotebookId>) {
        if let Some(f) = self.inner.on_select.borrow().as_ref() {
            f(id);
        }
    }

    /// Rebuild the entire tree from `state.workspace`. Call this after
    /// startup and after any mutation that could affect the tree's shape
    /// or labels (new/renamed/deleted notebook, expand/collapse toggle,
    /// a note moving in/out changing a count badge).
    pub fn rebuild(&self, state: &SharedState) {
        while let Some(child) = self.inner.widget.first_child() {
            self.inner.widget.remove(&child);
        }

        let ws = state.workspace.borrow();
        let selected = *state.selected_notebook.borrow();

        // "All Notes" pseudo-entry (None).
        let total_notes = ws.all_notes().count();
        self.inner.widget.append(&self.build_row(
            "All Notes",
            total_notes,
            0,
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
        for notebook in ws.child_notebooks(parent) {
            let has_children = !ws.child_notebooks(Some(notebook.id)).is_empty();
            let count = ws.note_count(notebook.id);
            let row = self.build_row(
                &notebook.name,
                count,
                depth,
                has_children,
                Some(notebook.id),
                selected == Some(notebook.id),
                state,
            );
            self.inner.widget.append(&row);
            if notebook.expanded {
                self.append_children(Some(notebook.id), depth + 1, ws, selected, state);
            }
        }
    }

    fn build_row(
        &self,
        name: &str,
        count: usize,
        depth: usize,
        has_children: bool,
        id: Option<NotebookId>,
        is_selected: bool,
        state: &SharedState,
    ) -> GtkBox {
        let row = GtkBox::new(Orientation::Horizontal, 6);
        row.set_margin_start(10 + (depth as i32) * 16);
        row.add_css_class("al-notebook-row");
        if is_selected {
            row.add_css_class("selected");
        }

        if has_children {
            let chevron_icon = if id.and_then(|i| ws_expanded(state, i)).unwrap_or(false) {
                aletheia_icons::IconName::ChevronDown
            } else {
                aletheia_icons::IconName::ChevronRight
            };
            let chevron = gtk::Image::from_resource(
                &chevron_icon.resource_path(aletheia_icons::IconVariant::Default),
            );
            chevron.set_pixel_size(12);
            row.append(&chevron);

            if let Some(nb_id) = id {
                let click = GestureClick::new();
                let state = state.clone();
                let this = self.clone();
                click.connect_pressed(move |_, _, _, _| {
                    let mut ws = state.workspace.borrow_mut();
                    if let Ok(nb) = ws.notebook_mut(nb_id) {
                        nb.expanded = !nb.expanded;
                        let updated = nb.clone();
                        drop(ws);
                        let _ = state.store.save_notebook(&updated);
                        this.rebuild(&state);
                    }
                });
                chevron.add_controller(click);
            }
        } else {
            let spacer = GtkBox::new(Orientation::Horizontal, 0);
            spacer.set_size_request(12, 1);
            row.append(&spacer);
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

        let click = GestureClick::new();
        let this = self.clone();
        click.connect_pressed(move |_, _, _, _| {
            this.emit_selected(id);
        });
        row.add_controller(click);

        row
    }
}

fn ws_expanded(state: &SharedState, id: NotebookId) -> Option<bool> {
    state
        .workspace
        .borrow()
        .notebook(id)
        .ok()
        .map(|n| n.expanded)
}

impl Default for NotebookTree {
    fn default() -> Self {
        Self::new()
    }
}

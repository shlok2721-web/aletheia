//! The leftmost column: back/collapse + search at the top, then the
//! [`notebook_tree::NotebookTree`] (which itself renders the "All Notes"
//! row plus the nested notebook list). Matches the reference screenshot's
//! first column.

mod notebook_tree;

pub use notebook_tree::NotebookTree;

use crate::state::SharedState;
use crate::widgets::IconButton;
use aletheia_core::{Notebook, NotebookId};
use aletheia_icons::IconName;
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Label, Orientation, ScrolledWindow};

#[derive(Clone)]
pub struct Sidebar {
    pub widget: GtkBox,
    pub tree: NotebookTree,
}

impl Sidebar {
    pub fn new(state: &SharedState) -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 0);
        widget.add_css_class("al-sidebar");
        widget.set_width_request(230);

        // --- header row: collapse + search -----------------------------
        let header = GtkBox::new(Orientation::Horizontal, 4);
        header.set_margin_top(8);
        header.set_margin_bottom(4);
        header.set_margin_start(8);
        header.set_margin_end(8);
        let collapse_btn = IconButton::new(IconName::ChevronLeft);
        collapse_btn.set_tooltip("Collapse sidebar");
        let search_btn = IconButton::new(IconName::Search);
        search_btn.set_tooltip("Search notes");
        header.append(&collapse_btn.widget);
        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);
        header.append(&search_btn.widget);
        widget.append(&header);

        // --- "NOTEBOOKS" section label + collapse-all/add buttons ------
        let section = GtkBox::new(Orientation::Horizontal, 4);
        section.add_css_class("al-sidebar-section-label");
        let section_label = Label::builder()
            .label("NOTEBOOKS")
            .halign(Align::Start)
            .hexpand(true)
            .build();
        section.append(&section_label);
        let collapse_all_btn = IconButton::with_size(IconName::CollapseAll, 13);
        collapse_all_btn.set_tooltip("Collapse all");
        let add_btn = IconButton::with_size(IconName::Plus, 13);
        add_btn.set_tooltip("New notebook");
        section.append(&collapse_all_btn.widget);
        section.append(&add_btn.widget);
        widget.append(&section);

        // --- scrollable tree --------------------------------------------
        let tree = NotebookTree::new();
        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(tree.widget())
            .build();
        widget.append(&scroller);

        // --- wire up actions ---------------------------------------------
        {
            let state = state.clone();
            let tree = tree.clone();
            add_btn.connect_clicked(move |_| {
                let parent = *state.selected_notebook.borrow();
                let notebook = Notebook::new("New Notebook", parent);
                {
                    let mut ws = state.workspace.borrow_mut();
                    ws.insert_notebook(notebook.clone());
                }
                let _ = state.store.save_notebook(&notebook);
                tree.rebuild(&state);
            });
        }
        {
            let state = state.clone();
            let tree = tree.clone();
            collapse_all_btn.connect_clicked(move |_| {
                collapse_all(&state);
                tree.rebuild(&state);
            });
        }

        tree.rebuild(state);

        Self { widget, tree }
    }

    pub fn connect_notebook_selected(&self, f: impl Fn(Option<NotebookId>) + 'static) {
        self.tree.connect_selected(f);
    }

    pub fn rebuild(&self, state: &SharedState) {
        self.tree.rebuild(state);
    }
}

fn collapse_all(state: &SharedState) {
    let ids: Vec<NotebookId> = {
        let ws = state.workspace.borrow();
        ws.all_notebooks().map(|n| n.id).collect()
    };
    let mut ws = state.workspace.borrow_mut();
    for id in ids {
        if let Ok(nb) = ws.notebook_mut(id) {
            nb.expanded = false;
            let _ = state.store.save_notebook(nb);
        }
    }
}

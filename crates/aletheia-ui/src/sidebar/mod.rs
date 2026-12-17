//! The leftmost column: back/collapse + search at the top, then the
//! [`notebook_tree::NotebookTree`] (which itself renders the "All Notes"
//! row plus the nested notebook list). Matches the reference screenshot's
//! first column.

mod notebook_tree;

pub use notebook_tree::NotebookTree;

use crate::config::MIN_SIDEBAR_WIDTH;
use crate::state::SharedState;
use crate::widgets::{confirm, IconButton};
use aletheia_core::{NotebookId, NotebookKind, TagId};
use aletheia_icons::{IconName, IconVariant};
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Label, Orientation, ScrolledWindow};
use std::cell::RefCell;
use std::rc::Rc;

type TagCallback = Rc<RefCell<Option<Box<dyn Fn(Option<TagId>)>>>>;

#[derive(Clone)]
pub struct Sidebar {
    pub widget: GtkBox,
    pub tree: NotebookTree,
    /// The `<` button in the header; `AppWindow` connects it to collapse
    /// the whole sidebar pane.
    pub collapse_button: IconButton,
    /// Magnifier in the header; `AppWindow` connects it to the note-list
    /// search.
    pub search_button: IconButton,
    /// Gear at the bottom-left; opens the settings window.
    pub settings_button: IconButton,
    tags_section: GtkBox,
    tags_list: GtkBox,
    on_tag: TagCallback,
}

impl Sidebar {
    pub fn new(state: &SharedState) -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 0);
        widget.add_css_class("al-sidebar");
        widget.add_css_class("al-ui");
        // Minimum only: the real width comes from the draggable pane handle
        // and is persisted in `ui.conf` (see `AppWindow`).
        widget.set_width_request(MIN_SIDEBAR_WIDTH);

        // --- header row: collapse + search -----------------------------
        let header = GtkBox::new(Orientation::Horizontal, 4);
        header.set_margin_top(8);
        header.set_margin_bottom(4);
        header.set_margin_start(8);
        header.set_margin_end(8);
        let collapse_btn = IconButton::new(IconName::ChevronLeft);
        collapse_btn.set_tooltip("Collapse sidebar");
        let search_btn = IconButton::new(IconName::Search);
        search_btn.set_tooltip("Search all notes (Ctrl+Shift+F)");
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
        add_btn
            .set_tooltip("New top-level notebook or folder (right-click an entry for nested ones)");
        section.append(&collapse_all_btn.widget);
        section.append(&add_btn.widget);
        widget.append(&section);

        // --- scrollable tree --------------------------------------------
        let tree = NotebookTree::new(state);

        // Tags live below the notebook tree inside the same scroller.
        let tags_section = GtkBox::new(Orientation::Vertical, 0);
        let tags_label = Label::builder()
            .label("TAGS")
            .halign(Align::Start)
            .css_classes(["al-sidebar-section-label"])
            .build();
        tags_section.append(&tags_label);
        let tags_list = GtkBox::new(Orientation::Vertical, 0);
        tags_section.append(&tags_list);
        tags_section.set_visible(false);

        let content = GtkBox::new(Orientation::Vertical, 0);
        content.append(tree.widget());
        content.append(&tags_section);
        let scroller = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&content)
            .build();
        widget.append(&scroller);

        let footer = GtkBox::new(Orientation::Horizontal, 0);
        footer.set_margin_start(8);
        footer.set_margin_end(8);
        footer.set_margin_top(4);
        footer.set_margin_bottom(6);
        let settings_btn = IconButton::new(IconName::Settings);
        settings_btn.set_tooltip("Settings (Ctrl+,)");
        footer.append(&settings_btn.widget);
        widget.append(&footer);

        // --- wire up actions ---------------------------------------------
        // "+" opens a tiny menu: top-level notebook or folder. Nested ones
        // come from the row context menu (right-click).
        {
            let popover = gtk::Popover::new();
            popover.set_has_arrow(false);
            popover.add_css_class("al-context-menu");
            popover.set_parent(&add_btn.widget);
            {
                let popover = popover.clone();
                add_btn.widget.connect_destroy(move |_| popover.unparent());
            }
            let menu = GtkBox::new(Orientation::Vertical, 0);
            for (label, kind) in [
                ("New notebook", NotebookKind::Notebook),
                ("New folder", NotebookKind::Folder),
            ] {
                let text = Label::builder().label(label).halign(Align::Start).build();
                let item = gtk::Button::builder()
                    .child(&text)
                    .css_classes(["flat", "al-context-item"])
                    .build();
                let tree = tree.clone();
                let popover = popover.clone();
                item.connect_clicked(move |_| {
                    popover.popdown();
                    tree.create(kind, None);
                });
                menu.append(&item);
            }
            popover.set_child(Some(&menu));
            add_btn.connect_clicked(move |_| popover.popup());
        }
        {
            let state = state.clone();
            let tree = tree.clone();
            collapse_all_btn.connect_clicked(move |_| {
                collapse_all(&state);
                tree.rebuild(&state);
            });
        }

        let this = Self {
            widget,
            tree,
            collapse_button: collapse_btn,
            settings_button: settings_btn,
            search_button: search_btn,
            tags_section,
            tags_list,
            on_tag: Rc::new(RefCell::new(None)),
        };
        this.rebuild(state);
        this
    }

    /// Fired when a tag row is clicked (`Some`) or the active one is
    /// clicked again to clear the filter (`None`).
    pub fn connect_tag_selected(&self, f: impl Fn(Option<TagId>) + 'static) {
        *self.on_tag.borrow_mut() = Some(Box::new(f));
    }

    fn emit_tag(&self, tag: Option<TagId>) {
        if let Some(f) = self.on_tag.borrow().as_ref() {
            f(tag);
        }
    }

    fn rebuild_tags(&self, state: &SharedState) {
        while let Some(child) = self.tags_list.first_child() {
            self.tags_list.remove(&child);
        }
        let ws = state.workspace.borrow();
        let mut tags: Vec<_> = ws.all_tags().collect();
        tags.sort_by_key(|t| t.name.to_lowercase());
        self.tags_section.set_visible(!tags.is_empty());
        let selected = *state.selected_tag.borrow();

        for tag in tags {
            let id = tag.id;
            let count = ws.notes_with_tag(id).count();
            let row = GtkBox::new(Orientation::Horizontal, 6);
            row.set_margin_start(10);
            row.add_css_class("al-notebook-row");
            if selected == Some(id) {
                row.add_css_class("selected");
            }
            let icon =
                gtk::Image::from_resource(&IconName::Tag.resource_path(if selected == Some(id) {
                    IconVariant::Accent
                } else {
                    IconVariant::Default
                }));
            icon.set_pixel_size(13);
            row.append(&icon);
            let name = Label::builder()
                .label(&tag.name)
                .halign(Align::Start)
                .hexpand(true)
                .css_classes(["al-notebook-name"])
                .build();
            name.set_ellipsize(pango::EllipsizeMode::End);
            row.append(&name);
            let count_label = Label::builder()
                .label(count.to_string())
                .css_classes(["al-notebook-count"])
                .build();
            row.append(&count_label);

            let click = gtk::GestureClick::new();
            click.set_button(1);
            let this = self.clone();
            let is_selected = selected == Some(id);
            click.connect_pressed(move |_, _, _, _| {
                let this = this.clone();
                glib::idle_add_local_once(move || {
                    this.emit_tag(if is_selected { None } else { Some(id) });
                });
            });
            row.add_controller(click);

            // Right click: delete the tag (notes keep existing).
            let right = gtk::GestureClick::new();
            right.set_button(3);
            let this = self.clone();
            let state = state.clone();
            let tag_name = tag.name.clone();
            right.connect_pressed(move |_, _, _, _| {
                let this2 = this.clone();
                let state = state.clone();
                let window = this
                    .widget
                    .root()
                    .and_then(|r| r.downcast::<gtk::Window>().ok());
                confirm(
                    window.as_ref(),
                    &format!("Delete tag \"{tag_name}\"?"),
                    "The tag is removed from every note. The notes themselves are kept.",
                    "Delete tag",
                    move || {
                        let was_filtering = *state.selected_tag.borrow() == Some(id);
                        state.delete_tag(id);
                        this2.rebuild(&state);
                        if was_filtering {
                            this2.emit_tag(None);
                        }
                        this2.tree.emit_changed_public();
                    },
                );
            });
            row.add_controller(right);

            self.tags_list.append(&row);
        }
    }

    pub fn connect_notebook_selected(&self, f: impl Fn(Option<NotebookId>) + 'static) {
        self.tree.connect_selected(f);
    }

    /// Called after a notebook/folder is created, renamed or deleted.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.tree.connect_changed(f);
    }

    pub fn rebuild(&self, state: &SharedState) {
        self.tree.rebuild(state);
        self.rebuild_tags(state);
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

//! [`AppWindow`] — assembles [`crate::titlebar::Titlebar`],
//! [`crate::sidebar::Sidebar`], [`crate::notelist::NoteList`] and
//! [`crate::editor::EditorPane`] into the three-column layout from the
//! reference screenshot, and wires the selection flow between them:
//! sidebar notebook click -> note list shows that notebook's notes ->
//! note-list row click -> editor loads that note.
//!
//! ## Layout: two nested `gtk::Paned`
//! ```text
//! outer Paned ─ start: sidebar
//!             └ end:   inner Paned ─ start: note list
//!                                  └ end:   editor
//! ```
//! Dragging either handle resizes the pane; the new width is saved to
//! `ui.conf` (debounced) so it survives restarts. Either side pane can be
//! collapsed (header `<` buttons, the titlebar toggles, `Ctrl+1` /
//! `Ctrl+2`); the collapsed state is persisted too, and un-collapsing
//! restores the last dragged width.

use crate::config::{MAX_NOTELIST_WIDTH, MAX_SIDEBAR_WIDTH, MIN_NOTELIST_WIDTH, MIN_SIDEBAR_WIDTH};
use crate::editor::EditorPane;
use crate::notelist::NoteList;
use crate::sidebar::Sidebar;
use crate::state::SharedState;
use crate::style;
use crate::titlebar::Titlebar;
use crate::widgets::confirm;
use aletheia_core::{Note, NoteId};
use gtk::prelude::*;
use gtk::{gio, Application, ApplicationWindow, Box as GtkBox, Orientation};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

pub const APP_NAME: &str = "Aletheia";

/// How long after the last drag event the pane widths are written to disk.
const SAVE_DEBOUNCE_MS: u64 = 300;

pub struct AppWindow {
    pub window: ApplicationWindow,
    state: SharedState,
}

/// Everything needed to resize/collapse the two side panes.
#[derive(Clone)]
struct Layout {
    state: SharedState,
    outer: gtk::Paned,
    inner: gtk::Paned,
    sidebar: GtkBox,
    note_list: GtkBox,
    /// Debounced "write ui.conf".
    save: Rc<dyn Fn()>,
}

impl Layout {
    fn set_sidebar_collapsed(&self, collapsed: bool) {
        self.state.ui.borrow_mut().sidebar_collapsed = collapsed;
        self.sidebar.set_visible(!collapsed);
        if !collapsed {
            // Copy first: `set_position` notifies synchronously and the
            // handler borrows `ui` mutably.
            let width = self.state.ui.borrow().sidebar_width;
            self.outer.set_position(width);
        }
        (self.save)();
    }

    fn toggle_sidebar(&self) {
        let collapsed = self.state.ui.borrow().sidebar_collapsed;
        self.set_sidebar_collapsed(!collapsed);
    }

    fn set_notelist_collapsed(&self, collapsed: bool) {
        self.state.ui.borrow_mut().notelist_collapsed = collapsed;
        self.note_list.set_visible(!collapsed);
        if !collapsed {
            let width = self.state.ui.borrow().notelist_width;
            self.inner.set_position(width);
        }
        (self.save)();
    }

    fn toggle_notelist(&self) {
        let collapsed = self.state.ui.borrow().notelist_collapsed;
        self.set_notelist_collapsed(!collapsed);
    }
}

fn configure_pane(paned: &gtk::Paned) {
    paned.set_wide_handle(true); // bigger grab area
    paned.set_resize_start_child(false); // window growth goes to the editor
    paned.set_resize_end_child(true);
    paned.set_shrink_start_child(false);
    paned.set_shrink_end_child(false);
}

impl AppWindow {
    pub fn new(app: &Application, state: SharedState, version_label: &str) -> Self {
        let window = ApplicationWindow::builder()
            .application(app)
            .title(APP_NAME)
            .default_width(1400)
            .default_height(860)
            .css_classes(["al-window"])
            .build();

        let titlebar = Titlebar::new(APP_NAME, version_label);
        window.set_titlebar(Some(&titlebar.widget));

        let sidebar = Sidebar::new(&state);
        let note_list = NoteList::new(&state);
        let editor = EditorPane::new(&state);

        // --- resizable, collapsible panes ------------------------------------
        let outer = gtk::Paned::new(Orientation::Horizontal);
        let inner = gtk::Paned::new(Orientation::Horizontal);
        configure_pane(&outer);
        configure_pane(&inner);
        outer.set_start_child(Some(&sidebar.widget));
        outer.set_end_child(Some(&inner));
        inner.set_start_child(Some(note_list.widget()));
        inner.set_end_child(Some(editor.widget()));
        window.set_child(Some(&outer));

        let save: Rc<dyn Fn()> = {
            let state = state.clone();
            let generation = Rc::new(Cell::new(0u64));
            Rc::new(move || {
                let this_gen = generation.get() + 1;
                generation.set(this_gen);
                let state = state.clone();
                let generation = generation.clone();
                glib::timeout_add_local_once(Duration::from_millis(SAVE_DEBOUNCE_MS), move || {
                    // Only the last request in a burst of drag events writes.
                    if generation.get() == this_gen {
                        state.save_ui_config();
                    }
                });
            })
        };

        let layout = Layout {
            state: state.clone(),
            outer: outer.clone(),
            inner: inner.clone(),
            sidebar: sidebar.widget.clone(),
            note_list: note_list.widget().clone(),
            save,
        };

        // Restore the saved layout.
        {
            let ui = state.ui.borrow().clone();
            outer.set_position(ui.sidebar_width);
            inner.set_position(ui.notelist_width);
            layout.sidebar.set_visible(!ui.sidebar_collapsed);
            layout.note_list.set_visible(!ui.notelist_collapsed);
        }

        // Settings window (gear button, Ctrl+,).
        {
            let open_settings: Rc<dyn Fn()> = {
                let (window, state, note_list) = (window.clone(), state.clone(), note_list.clone());
                Rc::new(move || {
                    let (state2, nl) = (state.clone(), note_list.clone());
                    crate::settings::open(
                        window.upcast_ref(),
                        &state,
                        Rc::new(move || nl.rebuild(&state2)),
                    );
                })
            };
            let f = open_settings.clone();
            sidebar.settings_button.widget.connect_clicked(move |_| f());
            let action = gio::SimpleAction::new("settings", None);
            action.connect_activate(move |_, _| open_settings());
            app.add_action(&action);
            app.set_accels_for_action("app.settings", &["<Ctrl>comma"]);
        }

        // Pane positions only count as a *user* change while the handle is
        // being dragged. Compositor-driven resizes (tiling next to another
        // window on Wayland) shrink/grow the Paned and fire position
        // notifications too; those must not overwrite the saved widths.
        // After such a resize (max-position changes) the saved width is
        // re-applied, so the layout snaps back when the window grows again.
        let drag_outer = Rc::new(Cell::new(false));
        let drag_inner = Rc::new(Cell::new(false));
        type Saved = fn(&Layout) -> Option<i32>;
        let panes: [(gtk::Paned, Rc<Cell<bool>>, Saved); 2] = [
            (outer.clone(), drag_outer.clone(), |l| {
                let ui = l.state.ui.borrow();
                (!ui.sidebar_collapsed).then_some(ui.sidebar_width)
            }),
            (inner.clone(), drag_inner.clone(), |l| {
                let ui = l.state.ui.borrow();
                (!ui.notelist_collapsed).then_some(ui.notelist_width)
            }),
        ];
        for (paned, flag, saved) in panes {
            let drag = gtk::GestureDrag::new();
            drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            let (p, f) = (paned.clone(), flag.clone());
            drag.connect_drag_begin(move |_, x, _| {
                // Only presses on the divider itself (±14px) start a drag.
                f.set(((x as i32) - p.position()).abs() <= 14);
            });
            let f = flag.clone();
            drag.connect_drag_end(move |_, _, _| f.set(false));
            paned.add_controller(drag);

            let l = layout.clone();
            paned.connect_max_position_notify(move |p| {
                if !flag.get() {
                    if let Some(w) = saved(&l) {
                        p.set_position(w);
                    }
                }
            });
        }

        // Persist drags. While a pane is collapsed its Paned position is
        // meaningless, so those notifications are ignored.
        {
            let (layout, dragging) = (layout.clone(), drag_outer.clone());
            outer.connect_position_notify(move |paned| {
                if !dragging.get() || layout.state.ui.borrow().sidebar_collapsed {
                    return;
                }
                let width = paned.position().clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
                let changed = {
                    let mut ui = layout.state.ui.borrow_mut();
                    let changed = ui.sidebar_width != width;
                    ui.sidebar_width = width;
                    changed
                };
                if changed {
                    (layout.save)();
                }
            });
        }
        {
            let (layout, dragging) = (layout.clone(), drag_inner.clone());
            inner.connect_position_notify(move |paned| {
                if !dragging.get() || layout.state.ui.borrow().notelist_collapsed {
                    return;
                }
                let width = paned
                    .position()
                    .clamp(MIN_NOTELIST_WIDTH, MAX_NOTELIST_WIDTH);
                let changed = {
                    let mut ui = layout.state.ui.borrow_mut();
                    let changed = ui.notelist_width != width;
                    ui.notelist_width = width;
                    changed
                };
                if changed {
                    (layout.save)();
                }
            });
        }

        // Collapse / expand controls.
        {
            let layout = layout.clone();
            sidebar
                .collapse_button
                .connect_clicked(move |_| layout.set_sidebar_collapsed(true));
        }
        {
            let layout = layout.clone();
            note_list
                .collapse_button
                .connect_clicked(move |_| layout.set_notelist_collapsed(true));
        }
        {
            let layout = layout.clone();
            titlebar
                .toggle_sidebar_button
                .connect_clicked(move |_| layout.toggle_sidebar());
        }
        {
            let layout = layout.clone();
            titlebar
                .toggle_notelist_button
                .connect_clicked(move |_| layout.toggle_notelist());
        }
        {
            let action = gio::SimpleAction::new("toggle-sidebar", None);
            let layout = layout.clone();
            action.connect_activate(move |_, _| layout.toggle_sidebar());
            window.add_action(&action);
            app.set_accels_for_action("win.toggle-sidebar", &["<Ctrl>1"]);
        }
        {
            let action = gio::SimpleAction::new("toggle-notelist", None);
            let layout = layout.clone();
            action.connect_activate(move |_, _| layout.toggle_notelist());
            window.add_action(&action);
            app.set_accels_for_action("win.toggle-notelist", &["<Ctrl>2"]);
        }

        // --- wire selection flow -------------------------------------------
        {
            let state = state.clone();
            let note_list = note_list.clone();
            let sidebar2 = sidebar.clone();
            sidebar.connect_notebook_selected(move |notebook_id| {
                *state.selected_notebook.borrow_mut() = notebook_id;
                *state.selected_tag.borrow_mut() = None;
                sidebar2.rebuild(&state); // move the selection highlight
                note_list.set_notebook(notebook_id, &state);
            });
        }
        {
            // A tag row was clicked (or clicked again to clear): list that
            // tag's notes across every notebook.
            let state = state.clone();
            let note_list = note_list.clone();
            let sidebar2 = sidebar.clone();
            sidebar.connect_tag_selected(move |tag| {
                *state.selected_tag.borrow_mut() = tag;
                *state.selected_notebook.borrow_mut() = None;
                sidebar2.rebuild(&state);
                note_list.set_notebook(None, &state);
            });
        }
        {
            // Notebook/folder/tag created, renamed or deleted: refresh the
            // note list (header + rows) and the editor's breadcrumb/tags.
            let state = state.clone();
            let note_list = note_list.clone();
            let editor = editor.clone();
            sidebar.connect_changed(move || {
                let current = *state.selected_notebook.borrow();
                note_list.set_notebook(current, &state);
                editor.refresh_header(&state);
            });
        }
        {
            // Clicking an *existing* note opens it in view mode.
            let state = state.clone();
            let editor = editor.clone();
            let note_list2 = note_list.clone();
            note_list.connect_note_selected(move |note_id| {
                editor.load_note(note_id, &state);
                note_list2.rebuild(&state); // refresh selection highlight
            });
        }
        {
            let note_list = note_list.clone();
            let state = state.clone();
            editor.connect_saved(move || note_list.rebuild(&state));
        }
        {
            // Pin / favourite / tags changed in the editor header.
            let note_list = note_list.clone();
            let sidebar = sidebar.clone();
            let state = state.clone();
            editor.connect_changed(move || {
                note_list.rebuild(&state);
                sidebar.rebuild(&state);
            });
        }
        {
            // Pin / favourite / move changed from the note list's menu.
            let note_list2 = note_list.clone();
            let sidebar = sidebar.clone();
            let editor = editor.clone();
            let state = state.clone();
            note_list.connect_changed(move || {
                note_list2.rebuild(&state);
                sidebar.rebuild(&state);
                editor.refresh_header(&state);
            });
        }

        // --- deleting a note (note-list menu and editor details popover) ------
        let request_delete: Rc<dyn Fn(NoteId)> = {
            let state = state.clone();
            let window = window.clone();
            let note_list = note_list.clone();
            let sidebar = sidebar.clone();
            let editor = editor.clone();
            Rc::new(move |id: NoteId| {
                let title = state
                    .workspace
                    .borrow()
                    .note(id)
                    .map(|n| n.title.trim().to_string())
                    .unwrap_or_default();
                let title = if title.is_empty() {
                    "Untitled".to_string()
                } else {
                    title
                };
                let state = state.clone();
                let note_list = note_list.clone();
                let sidebar = sidebar.clone();
                let editor = editor.clone();
                confirm(
                    Some(window.upcast_ref::<gtk::Window>()),
                    &format!("Delete \"{title}\"?"),
                    "This permanently deletes the note.",
                    "Delete",
                    move || {
                        let was_open = *state.selected_note.borrow() == Some(id);
                        if was_open {
                            // Cancels (never flushes) the pending autosave.
                            editor.show_empty(&state);
                        }
                        state.delete_note(id);
                        if was_open {
                            let next = state
                                .workspace
                                .borrow()
                                .all_notes()
                                .max_by_key(|n| n.updated_at)
                                .map(|n| n.id);
                            if let Some(next) = next {
                                editor.load_note(next, &state);
                            }
                        }
                        note_list.rebuild(&state);
                        sidebar.rebuild(&state);
                    },
                );
            })
        };
        {
            let f = request_delete.clone();
            note_list.connect_delete_requested(move |id| f(id));
        }
        {
            let f = request_delete.clone();
            editor.connect_delete_requested(move |id| f(id));
        }

        // --- search ---------------------------------------------------------------
        let open_search: Rc<dyn Fn()> = {
            let layout = layout.clone();
            let note_list = note_list.clone();
            Rc::new(move || {
                if layout.state.ui.borrow().notelist_collapsed {
                    layout.set_notelist_collapsed(false);
                }
                note_list.focus_search();
            })
        };
        {
            let f = open_search.clone();
            sidebar.search_button.connect_clicked(move |_| f());
        }
        {
            let f = open_search.clone();
            titlebar.search_button.connect_clicked(move |_| f());
        }
        {
            let editor_for_callback = editor.clone();
            editor.connect_search_requested(move || editor_for_callback.focus_note_search());
        }
        {
            let action = gio::SimpleAction::new("find-in-note", None);
            let editor = editor.clone();
            action.connect_activate(move |_, _| editor.focus_note_search());
            window.add_action(&action);
            app.set_accels_for_action("win.find-in-note", &["<Ctrl>F"]);
        }
        {
            let action = gio::SimpleAction::new("search", None);
            let f = open_search.clone();
            action.connect_activate(move |_, _| f());
            window.add_action(&action);
            app.set_accels_for_action("win.search", &["<Ctrl><Shift>F"]);
        }

        // --- read / edit mode, fullscreen -------------------------------------------
        {
            let editor = editor.clone();
            titlebar
                .mode_button
                .connect_clicked(move |_| editor.toggle_mode());
        }
        {
            let action = gio::SimpleAction::new("toggle-mode", None);
            let editor = editor.clone();
            action.connect_activate(move |_, _| editor.toggle_mode());
            window.add_action(&action);
            app.set_accels_for_action("win.toggle-mode", &["<Ctrl>E"]);
        }
        let toggle_fullscreen: Rc<dyn Fn()> = {
            let window = window.clone();
            Rc::new(move || {
                if window.is_fullscreen() {
                    window.unfullscreen();
                } else {
                    window.fullscreen();
                }
            })
        };
        {
            let f = toggle_fullscreen.clone();
            titlebar.fullscreen_button.connect_clicked(move |_| f());
        }
        {
            let action = gio::SimpleAction::new("toggle-fullscreen", None);
            let f = toggle_fullscreen.clone();
            action.connect_activate(move |_, _| f());
            window.add_action(&action);
            app.set_accels_for_action("win.toggle-fullscreen", &["F11"]);
        }

        // --- creating notes: always opens in edit mode ------------------------
        let create_note: Rc<dyn Fn()> = {
            let state = state.clone();
            let sidebar = sidebar.clone();
            let note_list = note_list.clone();
            let editor = editor.clone();
            Rc::new(move || {
                let parent = *state.selected_notebook.borrow();
                let note = Note::new("Untitled", parent);
                state.workspace.borrow_mut().insert_note(note.clone());
                if let Err(e) = state.store.save_note(&note) {
                    log::error!("failed to save new note: {e}");
                }
                editor.load_new_note(note.id, &state);
                note_list.rebuild(&state);
                sidebar.rebuild(&state); // notebook note-count badge changed
            })
        };
        {
            let create_note = create_note.clone();
            titlebar
                .new_note_button
                .connect_clicked(move |_| create_note());
        }
        {
            let action = gio::SimpleAction::new("new-note", None);
            let create_note = create_note.clone();
            action.connect_activate(move |_, _| create_note());
            window.add_action(&action);
            app.set_accels_for_action("win.new-note", &["<Ctrl>N"]);
        }
        {
            // The note list's own `+` already inserted + saved the note.
            let state = state.clone();
            let sidebar = sidebar.clone();
            let note_list2 = note_list.clone();
            let editor = editor.clone();
            note_list.connect_note_created(move |note_id| {
                editor.load_new_note(note_id, &state);
                note_list2.rebuild(&state);
                sidebar.rebuild(&state);
            });
        }

        // --- initial selection: "All Notes", most recently updated note ---
        // (an existing note, so it opens in view mode)
        note_list.set_notebook(None, &state);
        let first_note_id = state
            .workspace
            .borrow()
            .all_notes()
            .max_by_key(|n| n.updated_at)
            .map(|n| n.id);
        if let Some(id) = first_note_id {
            editor.load_note(id, &state);
            note_list.rebuild(&state);
        } else {
            editor.show_empty(&state);
        }

        // --- flush autosave + layout on close ---------------------------------
        {
            let state = state.clone();
            let editor = editor.clone();
            window.connect_close_request(move |_| {
                editor.flush_pending_autosave(&state);
                state.save_ui_config();
                glib::Propagation::Proceed
            });
        }

        Self { window, state }
    }

    /// `aletheia --editUI`: see [`crate::style::enter_edit_ui_mode`].
    pub fn enable_edit_ui(&self) {
        let cfg = self.state.ui.borrow().clone();
        style::enter_edit_ui_mode(&self.window, &cfg);
    }
}

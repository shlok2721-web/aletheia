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
//!
//! ## Compositor-driven resizes (Wayland tiling)
//! When a tiling compositor squeezes the window (opened beside another
//! window), the panes shrink to fit, but the saved widths are left alone and
//! are re-applied as soon as the window has room again (neighbour closed,
//! window re-opened on an empty workspace). Only widths the user dragged
//! with the mouse are ever saved. See `PaneGuard` below.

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

/// Keeps one `gtk::Paned` handle at the width the *user* chose, no matter
/// what the compositor does to the window.
///
/// ## The problem
/// On Wayland tiling compositors the window is resized from the outside
/// (opened next to another window -> narrow; neighbour closed -> wide
/// again). When the window gets narrower than `sidebar + note list +
/// editor minimum`, GTK clamps the Paned's *stored* position to
/// `max-position`. Because the start child does not resize with the window
/// (`resize_start_child(false)`), the clamped value is then kept after the
/// window grows back, so the squeezed width looks permanent. Saving it to
/// `ui.conf` would make it truly permanent.
///
/// ## The approach
/// * Source of truth is the saved width (`desired`), never the Paned.
/// * A change of the Paned's allocated width or its min/max position means
///   the layout moved underneath us (compositor, the other Paned, a collapse
///   toggle). That is never saved; instead the desired width is re-applied.
/// * A position change with an *unchanged* layout while a mouse button is
///   held is a handle drag by the user, and only that is saved (`commit`).
/// * Re-applying happens from an idle callback, i.e. outside GTK's
///   size-allocate pass in which the notifications are emitted.
///
/// Button state comes from an `EventControllerLegacy` rather than a
/// `GestureDrag`: the Paned claims the press for its own handle gesture,
/// which cancels sibling gestures, and a cancelled `GestureDrag` does not
/// reliably report `drag-end` (the old flag could stay stuck at `true` and
/// let compositor resizes be saved as user choices).
struct PaneGuard {
    paned: gtk::Paned,
    /// Width the user chose; `None` while the pane is collapsed.
    desired: Box<dyn Fn() -> Option<i32>>,
    /// Called with the new width when the user drags the handle.
    commit: Box<dyn Fn(i32)>,
    /// A mouse button / touch is currently down inside the Paned.
    pressed: Cell<bool>,
    /// We are inside our own `set_position` call; ignore its notifications.
    restoring: Cell<bool>,
    /// An idle restore is already scheduled.
    restore_queued: Cell<bool>,
    /// `(width, min_position, max_position)` at the previous notification.
    layout: Cell<(i32, i32, i32)>,
    /// `(desired, min, max)` of the last restore attempt that did not end at
    /// the target; stops us retrying forever if GTK clamps differently.
    tried: Cell<Option<(i32, i32, i32)>>,
}

impl PaneGuard {
    fn install(
        paned: &gtk::Paned,
        desired: impl Fn() -> Option<i32> + 'static,
        commit: impl Fn(i32) + 'static,
    ) {
        let guard = Rc::new(Self {
            paned: paned.clone(),
            desired: Box::new(desired),
            commit: Box::new(commit),
            pressed: Cell::new(false),
            restoring: Cell::new(false),
            restore_queued: Cell::new(false),
            layout: Cell::new((-1, -1, -1)),
            tried: Cell::new(None),
        });

        // Raw button tracking (see the type docs for why not a gesture).
        let buttons = gtk::EventControllerLegacy::new();
        buttons.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let g = guard.clone();
            buttons.connect_event(move |_, event| {
                use gtk::gdk::EventType;
                match event.event_type() {
                    EventType::ButtonPress | EventType::TouchBegin => g.pressed.set(true),
                    EventType::ButtonRelease | EventType::TouchEnd | EventType::TouchCancel => {
                        g.pressed.set(false)
                    }
                    _ => {}
                }
                glib::Propagation::Proceed // observe only
            });
        }
        paned.add_controller(buttons);

        let g = guard.clone();
        paned.connect_position_notify(move |_| g.on_notify());
        let g = guard.clone();
        paned.connect_min_position_notify(move |_| g.on_notify());
        let g = guard.clone();
        paned.connect_max_position_notify(move |_| g.on_notify());

        // Also re-assert once the widget is actually on screen, so a window
        // that is first mapped at a squeezed size is corrected as soon as
        // it can be.
        let g = guard;
        paned.connect_map(move |_| g.queue_restore());
    }

    fn on_notify(self: &Rc<Self>) {
        if self.restoring.get() {
            return; // echo of our own set_position
        }
        let now = (
            self.paned.width(),
            self.paned.min_position(),
            self.paned.max_position(),
        );
        let layout_changed = self.layout.replace(now) != now;
        if (self.desired)().is_none() {
            return; // collapsed: the Paned position means nothing
        }
        if layout_changed {
            // Resized from outside. Never the user's drag, and a held
            // button here would only be a lost release, so forget it.
            self.pressed.set(false);
            self.tried.set(None);
            self.queue_restore();
        } else if self.pressed.get() {
            (self.commit)(self.paned.position()); // genuine handle drag
        } else {
            self.queue_restore();
        }
    }

    fn queue_restore(self: &Rc<Self>) {
        if self.restore_queued.replace(true) {
            return;
        }
        let g = self.clone();
        glib::idle_add_local_once(move || {
            g.restore_queued.set(false);
            g.restore();
        });
    }

    /// Put the handle back on the user's width, as far as the window allows.
    fn restore(&self) {
        let Some(want) = (self.desired)() else {
            return;
        };
        let (lo, hi) = (self.paned.min_position(), self.paned.max_position());
        // Not `i32::clamp`: that panics when lo > hi (tiny window).
        let target = want.min(hi).max(lo);
        if self.paned.position() == target {
            return;
        }
        if self.tried.get() == Some((want, lo, hi)) {
            return; // already tried with these exact limits
        }
        self.tried.set(Some((want, lo, hi)));
        self.restoring.set(true);
        // Pass the *unclamped* width: GTK stores it, clamps it for the
        // current allocation, and uses the full value again once the window
        // has room.
        self.paned.set_position(want);
        self.restoring.set(false);
    }
}

impl AppWindow {
    pub fn new(app: &Application, state: SharedState, version_label: &str) -> Self {
        let window = ApplicationWindow::builder()
            .application(app)
            .title(APP_NAME)
            .default_width(1560)
            .default_height(940)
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
        outer.add_css_class("al-pane-outer");
        inner.add_css_class("al-pane-inner");
        outer.set_start_child(Some(&sidebar.widget));
        outer.set_end_child(Some(&inner));
        inner.set_start_child(Some(note_list.widget()));
        inner.set_end_child(Some(editor.widget()));
        // The window content sits in an overlay so a slim grip along its top
        // edge can resize the top bar by dragging.
        let content_overlay = gtk::Overlay::new();
        content_overlay.set_child(Some(&outer));
        content_overlay.add_overlay(&crate::titlebar::height_grip(&state));
        window.set_child(Some(&content_overlay));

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
            let open_settings: Rc<dyn Fn(crate::settings::Page)> = {
                let (window, state, note_list, editor) = (
                    window.clone(),
                    state.clone(),
                    note_list.clone(),
                    editor.clone(),
                );
                Rc::new(move |page| {
                    let (state2, nl) = (state.clone(), note_list.clone());
                    let (state3, ed) = (state.clone(), editor.clone());
                    crate::settings::open_page(
                        window.upcast_ref(),
                        &state,
                        Rc::new(move || nl.rebuild(&state2)),
                        Rc::new(move || {
                            let ui = state3.ui.borrow().clone();
                            ed.apply_appearance(&ui);
                        }),
                        page,
                    );
                })
            };
            let f = open_settings.clone();
            sidebar
                .settings_button
                .widget
                .connect_clicked(move |_| f(crate::settings::Page::General));
            let f = open_settings.clone();
            let action = gio::SimpleAction::new("settings", None);
            action.connect_activate(move |_, _| f(crate::settings::Page::General));
            app.add_action(&action);
            app.set_accels_for_action("app.settings", &["<Ctrl>comma"]);

            // Ctrl+/ (or Ctrl+?) jumps straight to the shortcuts page.
            let action = gio::SimpleAction::new("shortcuts", None);
            action.connect_activate(move |_, _| open_settings(crate::settings::Page::Shortcuts));
            app.add_action(&action);
            app.set_accels_for_action("app.shortcuts", &["<Ctrl>slash", "<Ctrl>question"]);
        }

        // --- keep each handle at the width the USER chose ---------------------
        // A tiling compositor (Hyprland, sway, ...) can squeeze this window
        // narrower than the saved layout. GTK then clamps the Paned's stored
        // position and would keep the squeezed value after the window grows
        // again. `PaneGuard` re-asserts the saved width whenever the layout
        // changes, and only ever saves widths the user dragged themselves.
        PaneGuard::install(
            &outer,
            {
                let state = state.clone();
                move || {
                    let ui = state.ui.borrow();
                    (!ui.sidebar_collapsed).then_some(ui.sidebar_width)
                }
            },
            {
                let (state, save) = (state.clone(), layout.save.clone());
                move |pos| {
                    let width = pos.clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
                    let changed = {
                        let mut ui = state.ui.borrow_mut();
                        let changed = ui.sidebar_width != width;
                        ui.sidebar_width = width;
                        changed
                    };
                    if changed {
                        save();
                    }
                }
            },
        );
        PaneGuard::install(
            &inner,
            {
                let state = state.clone();
                move || {
                    let ui = state.ui.borrow();
                    (!ui.notelist_collapsed).then_some(ui.notelist_width)
                }
            },
            {
                let (state, save) = (state.clone(), layout.save.clone());
                move |pos| {
                    let width = pos.clamp(MIN_NOTELIST_WIDTH, MAX_NOTELIST_WIDTH);
                    let changed = {
                        let mut ui = state.ui.borrow_mut();
                        let changed = ui.notelist_width != width;
                        ui.notelist_width = width;
                        changed
                    };
                    if changed {
                        save();
                    }
                }
            },
        );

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
            let action = gio::SimpleAction::new("replace-in-note", None);
            let editor = editor.clone();
            action.connect_activate(move |_, _| editor.focus_note_replace());
            window.add_action(&action);
            app.set_accels_for_action("win.replace-in-note", &["<Ctrl>H"]);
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

        // --- initial selection: reopen the note that was open on last
        // close (see `AppState::new`), landing the note list on whichever
        // notebook actually contains it. If nothing was remembered (first
        // launch) or that note is gone, fall back to the single most
        // recently updated note overall, same as a freshly deleted note's
        // fallback above — never defaulting to "Quick Access" just because
        // it's first in the sidebar.
        note_list.set_notebook(*state.selected_notebook.borrow(), &state);
        let first_note_id = (*state.selected_note.borrow()).or_else(|| {
            state
                .workspace
                .borrow()
                .all_notes()
                .max_by_key(|n| n.updated_at)
                .map(|n| n.id)
        });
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

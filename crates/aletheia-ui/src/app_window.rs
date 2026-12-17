//! [`AppWindow`] — assembles [`crate::titlebar::Titlebar`],
//! [`crate::sidebar::Sidebar`], [`crate::notelist::NoteList`] and
//! [`crate::editor::EditorPane`] into the three-column layout from the
//! reference screenshot, and wires the selection flow between them:
//! sidebar notebook click -> note list shows that notebook's notes ->
//! note-list row click -> editor loads that note.

use crate::editor::EditorPane;
use crate::notelist::NoteList;
use crate::sidebar::Sidebar;
use crate::state::SharedState;
use crate::titlebar::Titlebar;
use aletheia_core::Note;
use gtk::prelude::*;
use gtk::{Application, ApplicationWindow, Box as GtkBox, Orientation};

pub const APP_NAME: &str = "Aletheia";

pub struct AppWindow {
    pub window: ApplicationWindow,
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

        let body = GtkBox::new(Orientation::Horizontal, 0);

        let sidebar = Sidebar::new(&state);
        let note_list = NoteList::new(&state);
        let editor = EditorPane::new(&state);

        body.append(&sidebar.widget);
        body.append(note_list.widget());
        body.append(editor.widget());
        window.set_child(Some(&body));

        // --- wire selection flow -------------------------------------------
        {
            let state = state.clone();
            let note_list = note_list.clone();
            sidebar.connect_notebook_selected(move |notebook_id| {
                *state.selected_notebook.borrow_mut() = notebook_id;
                note_list.set_notebook(notebook_id, &state);
            });
        }
        {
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
            let state = state.clone();
            let sidebar = sidebar.clone();
            let note_list = note_list.clone();
            let editor = editor.clone();
            titlebar.new_note_button.connect_clicked(move |_| {
                let parent = *state.selected_notebook.borrow();
                let note = Note::new("Untitled", parent);
                {
                    let mut ws = state.workspace.borrow_mut();
                    ws.insert_note(note.clone());
                }
                let _ = state.store.save_note(&note);
                note_list.rebuild(&state);
                sidebar.rebuild(&state); // notebook note-count badge changed
                editor.load_note(note.id, &state);
            });
        }

        // --- initial selection: "All Notes", most recently updated note ---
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
        }

        // --- flush autosave on close so a quit never loses the last debounce
        //     window of typing -------------------------------------------------
        {
            let state = state.clone();
            let editor = editor.clone();
            window.connect_close_request(move |_| {
                editor.flush_pending_autosave(&state);
                glib::Propagation::Proceed
            });
        }

        Self { window }
    }
}

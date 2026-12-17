//! Application-wide `GAction`s and their keyboard accelerators.
//!
//! Deliberately minimal for v0.1 — just enough that the app doesn't feel
//! broken without a menu bar (`Ctrl+Q` to quit, `Ctrl+N` for a new note).
//! Per-note actions that need to know *which* note (delete, pin, favorite,
//! move to notebook) aren't wired as `GAction`s yet; they're invoked
//! directly from the relevant widget's click handler (see
//! `notelist::NoteList`/`sidebar::NotebookTree`). Converting them to
//! proper `GAction`s (so they could also be driven from a future
//! command-palette — note the `Command` icon already sitting unused in
//! the editor header row) is tracked in HANDOFF.md.

use crate::state::SharedState;
use gtk::prelude::*;
use gtk::{gio, Application};

pub fn install(app: &Application, state: &SharedState) {
    let quit = gio::SimpleAction::new("quit", None);
    {
        let app = app.clone();
        quit.connect_activate(move |_, _| app.quit());
    }
    app.add_action(&quit);
    app.set_accels_for_action("app.quit", &["<Ctrl>Q"]);

    let new_note = gio::SimpleAction::new("new-note", None);
    {
        let state = state.clone();
        new_note.connect_activate(move |_, _| {
            // The actual window-level wiring for "create a note and
            // select it" lives in `app_window.rs` (it needs references to
            // the note-list/editor widgets this module doesn't have). This
            // action exists so `<Ctrl>N` is reserved and documented even
            // before that wiring is attached; `AppWindow::new` is expected
            // to additionally connect a window-local handler. See
            // HANDOFF.md: unifying these into one call site is a good
            // small follow-up task.
            let _ = &state;
            log::debug!("app.new-note activated (global accelerator)");
        });
    }
    app.add_action(&new_note);
    app.set_accels_for_action("app.new-note", &["<Ctrl>N"]);
}

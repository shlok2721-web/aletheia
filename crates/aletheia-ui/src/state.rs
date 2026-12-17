//! [`AppState`] — the single piece of shared, mutable state every panel
//! (sidebar, note list, editor) reads from and writes to.
//!
//! ## Why `Rc<RefCell<..>>` instead of a message-passing / Elm-style
//! architecture?
//! GTK's main loop is single-threaded and callback-driven (signal
//! handlers), which is exactly the environment `Rc<RefCell<T>>` is
//! designed for: no data race is possible because nothing runs
//! concurrently, so the only thing `RefCell` is guarding against is
//! *reentrant* borrows (e.g. a signal handler that's still holding a
//! borrow triggering another signal that wants to borrow again) — a bug
//! category that shows up immediately as a panic during development
//! rather than silently, which is the right failure mode here. A full
//! message-passing architecture (à la Relm4/Elm) is a legitimate
//! alternative and was considered; it was not chosen for v0.1 because it
//! would mean writing significantly more plumbing before a single pixel
//! renders, trading off against "ship the UI fast" — see HANDOFF.md's
//! open questions if this ever needs revisiting (e.g. if the app grows
//! complex enough that ad-hoc `Rc<RefCell<_>>` wiring becomes hard to
//! follow).
//!
//! Every panel holds a clone of `SharedState` (cloning an `Rc` is cheap —
//! just a refcount bump) and calls `.borrow()`/`.borrow_mut()` for the
//! duration of a single signal handler invocation only; nothing stores a
//! long-lived borrow across an `await` point or a nested callback.

use crate::config::UiConfig;
use aletheia_core::{NoteId, NotebookId, Workspace};
use aletheia_storage::Store;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    /// Raw Markdown source, editable. Used for newly created notes.
    Source,
    /// Rendered preview via `aletheia-render-gtk`, read-only. The default
    /// when opening an existing note. Toggled by the "View Mode" pill in the editor header (see the reference
    /// screenshot's top-right "View Mode" button).
    Preview,
}

pub struct AppState {
    pub store: Rc<Store>,
    pub workspace: RefCell<Workspace>,
    /// `None` means the "All Notes" pseudo-notebook (far-left icon rail
    /// entry in the reference screenshot) is active.
    pub selected_notebook: RefCell<Option<NotebookId>>,
    pub selected_note: RefCell<Option<NoteId>>,
    pub view_mode: RefCell<ViewMode>,
    /// Persisted layout/zoom settings (see [`crate::config`]).
    pub ui: RefCell<UiConfig>,
}

pub type SharedState = Rc<AppState>;

impl AppState {
    pub fn new(store: Store, workspace: Workspace) -> SharedState {
        Rc::new(Self {
            store: Rc::new(store),
            workspace: RefCell::new(workspace),
            selected_notebook: RefCell::new(None),
            selected_note: RefCell::new(None),
            // Opening an existing note starts in `Preview`; a freshly created
            // note switches to `Source` explicitly (see `EditorPane::load_note`).
            view_mode: RefCell::new(ViewMode::Preview),
            ui: RefCell::new(UiConfig::load()),
        })
    }

    /// Write the current UI settings (pane widths, zoom, ...) to disk.
    pub fn save_ui_config(&self) {
        self.ui.borrow().save();
    }

    /// Persist the currently-selected note's body and bump its
    /// `updated_at`, then save it. Called by the editor's autosave timer
    /// (see `editor/mod.rs`). Logs and swallows storage errors rather than
    /// panicking or popping a blocking dialog — a failed autosave should
    /// not interrupt typing; see HANDOFF.md for adding a visible "unsaved
    /// changes" / retry indicator instead of only logging.
    pub fn save_current_note_body(&self, body: &str) {
        let Some(note_id) = *self.selected_note.borrow() else {
            return;
        };
        let mut ws = self.workspace.borrow_mut();
        let Ok(note) = ws.note_mut(note_id) else {
            return;
        };
        note.set_body(body);
        if let Err(e) = self.store.save_note(note) {
            log::error!("failed to save note {note_id}: {e}");
        }
    }
}

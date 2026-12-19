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
use aletheia_core::{Note, NoteId, NotebookId, Tag, TagId, Workspace};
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
    /// `None` means the "Quick Access" pseudo-notebook (far-left icon rail
    /// entry in the reference screenshot) is active — notes explicitly
    /// pinned there, not every note (see `aletheia_core::Workspace::pinned_notes`).
    pub selected_notebook: RefCell<Option<NotebookId>>,
    pub selected_note: RefCell<Option<NoteId>>,
    /// Active tag filter (sidebar "TAGS" section). `None` = no filter.
    pub selected_tag: RefCell<Option<TagId>>,
    pub view_mode: RefCell<ViewMode>,
    /// Persisted layout/zoom settings (see [`crate::config`]).
    pub ui: RefCell<UiConfig>,
}

pub type SharedState = Rc<AppState>;

impl AppState {
    pub fn new(store: Store, mut workspace: Workspace) -> SharedState {
        seed_first_run(&store, &mut workspace);
        let ui = UiConfig::load();
        // Reopen whatever note was open when the app last closed, rather
        // than always landing on "Quick Access" — but only if it still
        // exists (it may have been deleted since, from this machine or
        // another synced copy).
        let last_note: Option<NoteId> = ui
            .last_opened_note
            .as_deref()
            .and_then(|s| s.parse().ok())
            .filter(|id| workspace.note(*id).is_ok());
        let last_notebook = last_note.and_then(|id| workspace.note(id).ok()?.notebook_id);
        Rc::new(Self {
            store: Rc::new(store),
            workspace: RefCell::new(workspace),
            selected_notebook: RefCell::new(last_notebook),
            selected_note: RefCell::new(last_note),
            selected_tag: RefCell::new(None),
            // Opening an existing note starts in `Preview`; a freshly created
            // note switches to `Source` explicitly (see `EditorPane::load_note`).
            view_mode: RefCell::new(ViewMode::Preview),
            ui: RefCell::new(ui),
        })
    }

    /// Write the current UI settings (pane widths, zoom, ...) to disk.
    pub fn save_ui_config(&self) {
        self.ui.borrow().save();
    }

    /// Remember `id` as the note to reopen on next launch (see `Self::new`).
    /// Called whenever a note is actually opened in the editor, not on
    /// every keystroke — so this is a plain save, not debounced.
    pub fn note_opened(&self, id: NoteId) {
        let changed = {
            let mut ui = self.ui.borrow_mut();
            let new = Some(id.to_string());
            if ui.last_opened_note == new {
                false
            } else {
                ui.last_opened_note = new;
                true
            }
        };
        if changed {
            self.save_ui_config();
        }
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

    /// Persist one note exactly as it is in the workspace (no timestamp
    /// bump). Errors are logged, never fatal.
    pub fn persist_note(&self, id: NoteId) {
        let note = self.workspace.borrow().note(id).ok().cloned();
        if let Some(note) = note {
            if let Err(e) = self.store.save_note(&note) {
                log::error!("failed to save note {id}: {e}");
            }
        }
    }

    /// Delete a note from memory, the database and the search index.
    pub fn delete_note(&self, id: NoteId) {
        self.workspace.borrow_mut().remove_note(id);
        if let Err(e) = self.store.delete_note(id) {
            log::error!("failed to delete note {id}: {e}");
        }
        if *self.selected_note.borrow() == Some(id) {
            *self.selected_note.borrow_mut() = None;
        }
    }

    /// Flip the pinned flag; returns the new value.
    pub fn toggle_pinned(&self, id: NoteId) -> Option<bool> {
        let value = {
            let mut ws = self.workspace.borrow_mut();
            let note = ws.note_mut(id).ok()?;
            note.pinned = !note.pinned;
            note.pinned
        };
        self.persist_note(id);
        Some(value)
    }

    /// Flip the favourite flag; returns the new value.
    pub fn toggle_favorite(&self, id: NoteId) -> Option<bool> {
        let value = {
            let mut ws = self.workspace.borrow_mut();
            let note = ws.note_mut(id).ok()?;
            note.favorite = !note.favorite;
            note.favorite
        };
        self.persist_note(id);
        Some(value)
    }

    /// Move a note into `notebook` (`None` = unfiled).
    pub fn move_note(&self, id: NoteId, notebook: Option<NotebookId>) {
        {
            let mut ws = self.workspace.borrow_mut();
            if let Ok(note) = ws.note_mut(id) {
                note.notebook_id = notebook;
                note.touch();
            }
        }
        self.persist_note(id);
    }

    /// Attach a tag (found case-insensitively by name, or created) to a
    /// note. Returns the tag's id, or `None` for an empty name.
    pub fn add_tag_to_note(&self, note_id: NoteId, raw_name: &str) -> Option<TagId> {
        let name = raw_name.trim().trim_start_matches('#').trim();
        if name.is_empty() {
            return None;
        }
        let existing = self.workspace.borrow().tag_by_name(name).cloned();
        let tag = match existing {
            Some(t) => t,
            None => {
                let t = Tag::new(name);
                if let Err(e) = self.store.save_tag(&t) {
                    log::error!("failed to save tag {name:?}: {e}");
                    return None;
                }
                self.workspace.borrow_mut().insert_tag(t.clone());
                t
            }
        };
        if let Ok(note) = self.workspace.borrow_mut().note_mut(note_id) {
            note.add_tag(tag.id);
        }
        self.persist_note(note_id);
        Some(tag.id)
    }

    pub fn remove_tag_from_note(&self, note_id: NoteId, tag: TagId) {
        if let Ok(note) = self.workspace.borrow_mut().note_mut(note_id) {
            note.remove_tag(tag);
        }
        self.persist_note(note_id);
    }

    /// Delete a tag everywhere (notes keep existing, just lose the label).
    pub fn delete_tag(&self, tag: TagId) {
        let affected: Vec<NoteId> = self
            .workspace
            .borrow()
            .notes_with_tag(tag)
            .map(|n| n.id)
            .collect();
        self.workspace.borrow_mut().remove_tag(tag);
        if let Err(e) = self.store.delete_tag(tag) {
            log::error!("failed to delete tag {tag}: {e}");
        }
        for id in affected {
            self.persist_note(id);
        }
        if *self.selected_tag.borrow() == Some(tag) {
            *self.selected_tag.borrow_mut() = None;
        }
    }
}

const WELCOME_BODY: &str = "\
# Welcome to Aletheia

A calm place for your notes. Everything is stored locally in one SQLite file.

## Quick tour

- **New note** — `Ctrl+N`
- **Find in this note** — `Ctrl+F`; use `Enter` / `Shift+Enter` to move between matches
- **Search all notes** — `Ctrl+Shift+F` searches titles and bodies
- **Edit / view** — `Ctrl+E` switches between Markdown source and rendered view
- **Panels** — `Ctrl+1` toggles notebooks; `Ctrl+2` toggles the notes list
- **Zoom** — `Ctrl++` / `Ctrl+-`; reset with `Ctrl+0`
- **Fullscreen** — `F11`; **quit** — `Ctrl+Q`
- **All shortcuts** — `Ctrl+/`, or Settings → Keyboard shortcuts
- Right-click a notebook, note or tag for more actions

## Writing shortcuts

- `Ctrl+B` bold · `Ctrl+I` italic · `Ctrl+U` underline · `Ctrl+K` link
- `Ctrl+Shift+X` strikethrough · `Ctrl+Shift+M` highlight · `Ctrl+Shift+H` cycle headings
- `Ctrl+Shift+L` bulleted list · `Ctrl+Shift+O` numbered list · `Ctrl+Shift+T` task list
- `Ctrl+Shift+Q` quote · `Ctrl+Shift+I` insert image · `Ctrl+backtick` inline code
- `Ctrl+Alt+C` code block · `Ctrl+Alt+S` superscript · `Ctrl+Alt+L` subscript
- `Ctrl+Alt+T` table · `Ctrl+Shift+D` divider · `Ctrl+]` / `Ctrl+[` indent / outdent
- `Ctrl+Z` undo · `Ctrl+Shift+Z` or `Ctrl+Y` redo

Press `Enter` inside a list and the next bullet appears by itself.

Insert a local image with `Ctrl+Shift+I`. In Preview, drag the small `↘` handle
on an image to resize it; the width is saved in the note. The note references
the selected image file rather than copying it into the notes database.

Markdown pipe tables and common safe HTML tables render in Preview, filling the
window width. Drag a column border to resize it; double-click a border to fit
the window again. Common
HTML headings, paragraphs, lists, blockquotes, links, images, code blocks and
inline formatting are also supported.

1. Numbered lists work
2. So do nested ones
   - like this
   - and this

- [ ] Task lists
- [x] Check things off

> Quotes look like this.

[Visit the Markdown guide](https://commonmark.org/help/)
";

/// On the very first launch (empty database, `PRAGMA user_version` still 0)
/// create a Welcome note. `user_version` is then bumped so deleting every
/// note later never brings the welcome note back.
fn seed_first_run(store: &Store, workspace: &mut Workspace) {
    let version: i64 = store
        .with_raw_connection(
            |c| Ok(c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?),
        )
        .unwrap_or(1);
    if version != 0 {
        return;
    }
    if workspace.all_notes().next().is_none() && workspace.all_notebooks().next().is_none() {
        let mut note = Note::new("Welcome to Aletheia", None);
        note.set_body(WELCOME_BODY);
        note.pinned = true;
        if let Err(e) = store.save_note(&note) {
            log::error!("failed to create welcome note: {e}");
        } else {
            workspace.insert_note(note);
        }
    }
    let _ = store.with_raw_connection(|c| Ok(c.pragma_update(None, "user_version", 1)?));
}

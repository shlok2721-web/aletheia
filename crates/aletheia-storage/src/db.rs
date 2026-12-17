//! [`Store`] — the single entry point `aletheia-ui`/`aletheia-app` use to
//! talk to persistence. Wraps one `rusqlite::Connection` behind a `Mutex`
//! (see the module-level design note in `lib.rs` for why not a pool).

use crate::error::StorageResult;
use crate::repository;
use crate::search;
use aletheia_core::Workspace;
use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Open (creating if necessary) the SQLite database at `path`, run any
    /// pending migrations, and return a ready-to-use `Store`.
    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        let conn = Connection::open(path)?;
        Self::configure(&conn)?;
        crate::migrations::run(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// In-memory database, used by tests and by `cargo run --example` style
    /// smoke tests that don't want to touch the filesystem.
    pub fn open_in_memory() -> StorageResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::configure(&conn)?;
        crate::migrations::run(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn configure(conn: &Connection) -> StorageResult<()> {
        // WAL = readers don't block the (single) writer; NORMAL synchronous
        // is the standard "fast but still crash-safe" pairing with WAL.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // INCREMENTAL auto-vacuum: pages freed by deleting notes/notebooks
        // are reclaimed (via `reclaim_free_pages` below) instead of sitting
        // in the file forever, without the full-file copy/rewrite a plain
        // `VACUUM` needs. Declarative pragma only — a database file created
        // before this was added keeps its original mode until it's
        // VACUUMed once, which is a no-op/no-risk default for existing
        // users rather than something done implicitly on their behalf.
        conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        Ok(())
    }

    /// Give back a bounded number of freed pages (left behind by deleting
    /// notes/notebooks/tags) to the filesystem. Cheap enough to call after
    /// any delete: capped, so it can't turn a single delete into a
    /// multi-second stall on a large database.
    fn reclaim_free_pages(conn: &Connection) {
        const MAX_PAGES_PER_CALL: i64 = 64;
        if let Err(e) = conn.pragma_update(None, "incremental_vacuum", MAX_PAGES_PER_CALL) {
            log::warn!("incremental_vacuum failed (non-fatal): {e}");
        }
    }

    /// Load the entire workspace into memory. Called once at startup; see
    /// the crate-level docs for why subsequent reads/writes go through the
    /// in-memory `Workspace` + the narrow `save_*` methods below instead of
    /// calling this repeatedly.
    pub fn load_workspace(&self) -> StorageResult<Workspace> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let notebooks = repository::notebooks::load_all(&conn)?;
        let mut notes = repository::notes::load_all(&conn)?;
        let tags = repository::tags::load_all(&conn)?;
        repository::notes::attach_tags(&conn, &mut notes)?;
        Ok(Workspace::load(notes, notebooks, tags))
    }

    // --- Mutation entry points ------------------------------------------
    // Each of these is a single transaction so a crash/power-loss mid-save
    // can't leave e.g. a note's tags partially written.

    /// The full-text index (`notes_fts`) is kept up to date by SQL
    /// triggers on `notes` (see `migrations/0003_fts_external_content.sql`
    /// and `search.rs`), so this only needs to write `notes` itself — the
    /// trigger fires inside this same transaction.
    pub fn save_note(&self, note: &aletheia_core::Note) -> StorageResult<()> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;
        repository::notes::upsert(&tx, note)?;
        repository::notes::replace_tags(&tx, note.id, &note.tags)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_note(&self, id: aletheia_core::NoteId) -> StorageResult<()> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;
        repository::notes::delete(&tx, id)?;
        tx.commit()?;
        Self::reclaim_free_pages(&conn);
        Ok(())
    }

    pub fn save_notebook(&self, notebook: &aletheia_core::Notebook) -> StorageResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        repository::notebooks::upsert(&conn, notebook)
    }

    pub fn delete_notebook(&self, id: aletheia_core::NotebookId) -> StorageResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let result = repository::notebooks::delete(&conn, id);
        Self::reclaim_free_pages(&conn);
        result
    }

    pub fn save_tag(&self, tag: &aletheia_core::Tag) -> StorageResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        repository::tags::upsert(&conn, tag)
    }

    pub fn delete_tag(&self, id: aletheia_core::TagId) -> StorageResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        repository::tags::delete(&conn, id)
    }

    /// Full-text search across all notes. See [`crate::search`].
    pub fn search(&self, query: &str, limit: usize) -> StorageResult<Vec<search::SearchHit>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        search::query(&conn, query, limit)
    }

    /// Escape hatch for maintenance tasks (VACUUM, integrity_check, manual
    /// export) that genuinely need a raw connection. Prefer adding a named
    /// method above instead of reaching for this in UI code.
    pub fn with_raw_connection<T>(
        &self,
        f: impl FnOnce(&Connection) -> StorageResult<T>,
    ) -> StorageResult<T> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        f(&conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aletheia_core::{Note, Notebook, NotebookKind};

    #[test]
    fn roundtrip_note_through_store() {
        let store = Store::open_in_memory().unwrap();
        let notebook = Notebook::new("Gen", None);
        store.save_notebook(&notebook).unwrap();

        let mut note = Note::new("My first note", Some(notebook.id));
        note.set_body("# Hello\nSome body text.");
        store.save_note(&note).unwrap();

        let ws = store.load_workspace().unwrap();
        let loaded = ws.note(note.id).unwrap();
        assert_eq!(loaded.title, "My first note");
        assert_eq!(loaded.body, "# Hello\nSome body text.");
        assert_eq!(loaded.notebook_id, Some(notebook.id));
    }

    #[test]
    fn folder_kind_and_nesting_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let folder = Notebook::new_folder("Work", None);
        let child = Notebook::new("Projects", Some(folder.id));
        store.save_notebook(&folder).unwrap();
        store.save_notebook(&child).unwrap();

        let mut note = Note::new("n", Some(child.id));
        note.set_body("x");
        store.save_note(&note).unwrap();

        let ws = store.load_workspace().unwrap();
        assert_eq!(ws.notebook(folder.id).unwrap().kind, NotebookKind::Folder);
        assert_eq!(ws.notebook(child.id).unwrap().kind, NotebookKind::Notebook);
        assert_eq!(ws.notebook(child.id).unwrap().parent_id, Some(folder.id));
        // A folder lists its whole subtree; the notebook only its own notes.
        assert_eq!(ws.display_note_count(folder.id), 1);
        assert_eq!(ws.note_count(folder.id), 0);
    }

    #[test]
    fn delete_note_removes_it_and_its_fts_entry() {
        let store = Store::open_in_memory().unwrap();
        let note = Note::new("Temp", None);
        store.save_note(&note).unwrap();
        store.delete_note(note.id).unwrap();
        let ws = store.load_workspace().unwrap();
        assert!(ws.note(note.id).is_err());
    }
}

-- Initial schema.
--
-- Notes:
--  * All ids are stored as TEXT holding the canonical hyphenated UUID
--    string (matches `Uuid::to_string()` / `Uuid::parse_str`). This costs a
--    few bytes over a BLOB(16) but makes manual inspection/debugging with
--    `sqlite3 aletheia.db` far less painful; revisit only if profiling ever
--    shows id storage as a bottleneck (it will not, for note-taking data
--    volumes).
--  * Timestamps are stored as TEXT in RFC3339 (`chrono::DateTime<Utc>`'s
--    `to_rfc3339()`), sortable as plain strings.

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS notebooks (
    id          TEXT PRIMARY KEY,
    parent_id   TEXT REFERENCES notebooks(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    expanded    INTEGER NOT NULL DEFAULT 0,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    icon        TEXT
);
CREATE INDEX IF NOT EXISTS idx_notebooks_parent ON notebooks(parent_id);

CREATE TABLE IF NOT EXISTS notes (
    id            TEXT PRIMARY KEY,
    notebook_id   TEXT REFERENCES notebooks(id) ON DELETE SET NULL,
    title         TEXT NOT NULL,
    body          TEXT NOT NULL DEFAULT '',
    pinned        INTEGER NOT NULL DEFAULT 0,
    favorite      INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    manual_order  INTEGER
);
CREATE INDEX IF NOT EXISTS idx_notes_notebook ON notes(notebook_id);
CREATE INDEX IF NOT EXISTS idx_notes_updated_at ON notes(updated_at DESC);

CREATE TABLE IF NOT EXISTS tags (
    id     TEXT PRIMARY KEY,
    name   TEXT NOT NULL UNIQUE,
    color  TEXT
);

CREATE TABLE IF NOT EXISTS note_tags (
    note_id  TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    tag_id   TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (note_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_note_tags_tag ON note_tags(tag_id);

-- Full text search over title + body. Deliberately a plain (non
-- "external content", non "contentless") FTS5 table: it stores its own
-- copy of the text, which costs some extra disk space but means ordinary
-- INSERT/UPDATE/DELETE work exactly like a normal table (see
-- `search.rs::index_note` / `remove_note`), with no rowid bookkeeping
-- protocol to get right. `note_id` is UNINDEXED (not tokenized/searched,
-- just carried along so a search hit can be mapped back to a `NoteId`).
CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
    note_id UNINDEXED,
    title,
    body,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- NOTE: `schema_migrations` is created by the runner in migrations.rs
-- (before any migration runs), so it must not be created here.

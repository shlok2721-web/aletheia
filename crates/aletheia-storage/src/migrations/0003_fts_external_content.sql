-- Storage efficiency: `notes_fts` was a plain FTS5 table, which keeps a
-- full second copy of every note's title and body inside the index. For a
-- workspace with many/large notes that doubles the disk space spent on
-- note text alone. This migration switches it to an "external content"
-- FTS5 table: the index stores only the inverted-index structures, and
-- reads the actual title/body text straight from `notes` (by rowid) when
-- it needs to build a snippet, instead of storing its own copy.
--
-- `notes.id` is TEXT, not an INTEGER PRIMARY KEY, so `notes` still has an
-- ordinary implicit SQLite `rowid`; that rowid (stable across UPDATEs) is
-- what ties an FTS row back to its note.
--
-- Keeping the index in sync is now done with triggers (the standard,
-- documented pattern for external-content FTS5 tables) instead of the app
-- making matching INSERT/DELETE calls by hand on every note save/delete —
-- see `search.rs` and `db.rs`, which no longer touch `notes_fts` directly.
DROP TABLE IF EXISTS notes_fts;

CREATE VIRTUAL TABLE notes_fts USING fts5(
    title,
    body,
    content = 'notes',
    content_rowid = 'rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);

-- Build the index for any notes an upgrading database already has (a
-- brand-new database has none, but this migration runs for both).
INSERT INTO notes_fts(notes_fts) VALUES ('rebuild');

CREATE TRIGGER IF NOT EXISTS notes_fts_ai AFTER INSERT ON notes BEGIN
    INSERT INTO notes_fts (rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;

CREATE TRIGGER IF NOT EXISTS notes_fts_ad AFTER DELETE ON notes BEGIN
    INSERT INTO notes_fts (notes_fts, rowid, title, body)
        VALUES ('delete', old.rowid, old.title, old.body);
END;

CREATE TRIGGER IF NOT EXISTS notes_fts_au AFTER UPDATE ON notes BEGIN
    INSERT INTO notes_fts (notes_fts, rowid, title, body)
        VALUES ('delete', old.rowid, old.title, old.body);
    INSERT INTO notes_fts (rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;

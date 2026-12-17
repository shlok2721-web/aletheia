use crate::error::StorageResult;
use aletheia_core::{Note, NoteId, NotebookId, TagId};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, Row};
use std::collections::BTreeSet;

fn row_to_note(row: &Row) -> rusqlite::Result<Note> {
    let id: String = row.get("id")?;
    let notebook_id: Option<String> = row.get("notebook_id")?;
    let created_at: String = row.get("created_at")?;
    let updated_at: String = row.get("updated_at")?;
    let parse_ts = |s: &str| -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now())
    };
    Ok(Note {
        id: id.parse().map_err(|_| {
            rusqlite::Error::InvalidColumnType(0, "id".into(), rusqlite::types::Type::Text)
        })?,
        notebook_id: notebook_id.map(|s| s.parse()).transpose().map_err(|_| {
            rusqlite::Error::InvalidColumnType(1, "notebook_id".into(), rusqlite::types::Type::Text)
        })?,
        title: row.get("title")?,
        body: row.get("body")?,
        tags: BTreeSet::new(), // filled in by attach_tags
        pinned: row.get::<_, i64>("pinned")? != 0,
        favorite: row.get::<_, i64>("favorite")? != 0,
        created_at: parse_ts(&created_at),
        updated_at: parse_ts(&updated_at),
        manual_order: row.get("manual_order")?,
    })
}

pub fn load_all(conn: &Connection) -> StorageResult<Vec<Note>> {
    let mut stmt = conn.prepare(
        "SELECT id, notebook_id, title, body, pinned, favorite, created_at, updated_at, manual_order FROM notes",
    )?;
    let rows = stmt.query_map([], row_to_note)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Fill in each note's `tags` set with a single query (rather than N+1
/// queries per note) by loading the whole `note_tags` join table and
/// grouping client-side; fine at notes-app scale (thousands, not millions,
/// of rows) and much simpler than a correlated subquery per note.
pub fn attach_tags(conn: &Connection, notes: &mut [Note]) -> StorageResult<()> {
    use std::collections::HashMap;
    let mut by_note: HashMap<NoteId, BTreeSet<TagId>> = HashMap::new();
    let mut stmt = conn.prepare("SELECT note_id, tag_id FROM note_tags")?;
    let rows = stmt.query_map([], |row| {
        let note_id: String = row.get(0)?;
        let tag_id: String = row.get(1)?;
        Ok((note_id, tag_id))
    })?;
    for r in rows {
        let (note_id, tag_id) = r?;
        if let (Ok(n), Ok(t)) = (note_id.parse::<NoteId>(), tag_id.parse::<TagId>()) {
            by_note.entry(n).or_default().insert(t);
        }
    }
    for note in notes.iter_mut() {
        if let Some(tags) = by_note.remove(&note.id) {
            note.tags = tags;
        }
    }
    Ok(())
}

pub fn upsert(conn: &Connection, note: &Note) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO notes (id, notebook_id, title, body, pinned, favorite, created_at, updated_at, manual_order)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
            notebook_id  = excluded.notebook_id,
            title        = excluded.title,
            body         = excluded.body,
            pinned       = excluded.pinned,
            favorite     = excluded.favorite,
            updated_at   = excluded.updated_at,
            manual_order = excluded.manual_order",
        params![
            note.id.to_string(),
            note.notebook_id.map(|n| n.to_string()),
            note.title,
            note.body,
            note.pinned as i64,
            note.favorite as i64,
            note.created_at.to_rfc3339(),
            note.updated_at.to_rfc3339(),
            note.manual_order,
        ],
    )?;
    Ok(())
}

pub fn replace_tags(
    conn: &Connection,
    note_id: NoteId,
    tags: &BTreeSet<TagId>,
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM note_tags WHERE note_id = ?1",
        params![note_id.to_string()],
    )?;
    let mut stmt = conn.prepare("INSERT INTO note_tags (note_id, tag_id) VALUES (?1, ?2)")?;
    for tag in tags {
        stmt.execute(params![note_id.to_string(), tag.to_string()])?;
    }
    Ok(())
}

pub fn delete(conn: &Connection, id: NoteId) -> StorageResult<()> {
    conn.execute("DELETE FROM notes WHERE id = ?1", params![id.to_string()])?;
    Ok(())
}

#[allow(dead_code)]
pub fn by_notebook(conn: &Connection, notebook_id: NotebookId) -> StorageResult<Vec<Note>> {
    let mut stmt = conn.prepare(
        "SELECT id, notebook_id, title, body, pinned, favorite, created_at, updated_at, manual_order
         FROM notes WHERE notebook_id = ?1",
    )?;
    let rows = stmt.query_map(params![notebook_id.to_string()], row_to_note)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

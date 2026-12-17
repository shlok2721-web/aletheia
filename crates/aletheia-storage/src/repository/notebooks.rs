use crate::error::StorageResult;
use aletheia_core::{Notebook, NotebookId, NotebookKind};
use rusqlite::{params, Connection, Row};

fn row_to_notebook(row: &Row) -> rusqlite::Result<Notebook> {
    let id: String = row.get("id")?;
    let parent_id: Option<String> = row.get("parent_id")?;
    Ok(Notebook {
        id: id.parse().map_err(|_| {
            rusqlite::Error::InvalidColumnType(0, "id".into(), rusqlite::types::Type::Text)
        })?,
        parent_id: parent_id.map(|s| s.parse()).transpose().map_err(|_| {
            rusqlite::Error::InvalidColumnType(1, "parent_id".into(), rusqlite::types::Type::Text)
        })?,
        name: row.get("name")?,
        kind: NotebookKind::from_db_str(&row.get::<_, String>("kind")?),
        expanded: row.get::<_, i64>("expanded")? != 0,
        sort_order: row.get("sort_order")?,
        icon: row.get("icon")?,
    })
}

pub fn load_all(conn: &Connection) -> StorageResult<Vec<Notebook>> {
    let mut stmt = conn
        .prepare("SELECT id, parent_id, name, kind, expanded, sort_order, icon FROM notebooks")?;
    let rows = stmt.query_map([], row_to_notebook)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn upsert(conn: &Connection, notebook: &Notebook) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO notebooks (id, parent_id, name, kind, expanded, sort_order, icon)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
            parent_id  = excluded.parent_id,
            name       = excluded.name,
            kind       = excluded.kind,
            expanded   = excluded.expanded,
            sort_order = excluded.sort_order,
            icon       = excluded.icon",
        params![
            notebook.id.to_string(),
            notebook.parent_id.map(|p| p.to_string()),
            notebook.name,
            notebook.kind.as_db_str(),
            notebook.expanded as i64,
            notebook.sort_order,
            notebook.icon,
        ],
    )?;
    Ok(())
}

/// Deletes the notebook row. `ON DELETE CASCADE`/`SET NULL` foreign keys
/// (declared in the schema) handle child notebooks and notes: child
/// notebooks are cascade-deleted, notes in this notebook become unfiled
/// (`notebook_id = NULL`). If the UI wants different behaviour (e.g. "move
/// notes to parent notebook instead"), it must perform that re-parenting
/// itself *before* calling this, via `save_note`/`save_notebook`.
pub fn delete(conn: &Connection, id: NotebookId) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM notebooks WHERE id = ?1",
        params![id.to_string()],
    )?;
    Ok(())
}

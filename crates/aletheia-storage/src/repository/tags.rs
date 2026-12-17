use crate::error::StorageResult;
use aletheia_core::{Tag, TagId};
use rusqlite::{params, Connection, Row};

fn row_to_tag(row: &Row) -> rusqlite::Result<Tag> {
    let id: String = row.get("id")?;
    Ok(Tag {
        id: id.parse().map_err(|_| {
            rusqlite::Error::InvalidColumnType(0, "id".into(), rusqlite::types::Type::Text)
        })?,
        name: row.get("name")?,
        color: row.get("color")?,
    })
}

pub fn load_all(conn: &Connection) -> StorageResult<Vec<Tag>> {
    let mut stmt = conn.prepare("SELECT id, name, color FROM tags")?;
    let rows = stmt.query_map([], row_to_tag)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn upsert(conn: &Connection, tag: &Tag) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO tags (id, name, color) VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, color = excluded.color",
        params![tag.id.to_string(), tag.name, tag.color],
    )?;
    Ok(())
}

pub fn delete(conn: &Connection, id: TagId) -> StorageResult<()> {
    conn.execute("DELETE FROM tags WHERE id = ?1", params![id.to_string()])?;
    Ok(())
}

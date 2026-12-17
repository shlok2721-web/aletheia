//! Tiny forward-only migration runner.
//!
//! ## How to add a migration
//! 1. Create `src/migrations/NNNN_description.sql` (zero-padded, one more
//!    than the current highest number).
//! 2. Add it to the `MIGRATIONS` array below, in order. The tuple is
//!    `(version_number, sql_text)`.
//! 3. Never edit an already-released migration file — add a new one that
//!    alters the schema instead, the same way you would with any other
//!    migration framework. `schema_migrations` records which versions have
//!    already run on a given database file, so editing history after it
//!    has shipped will desync existing users' databases.

use crate::error::StorageResult;
use rusqlite::Connection;

const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("migrations/0001_init.sql")),
    (2, include_str!("migrations/0002_notebook_kind.sql")),
    (3, include_str!("migrations/0003_fts_external_content.sql")),
];

/// Highest schema version this build knows about. Exposed so [`crate::db::Store::open`]
/// can give a clear error if it opens a database written by a *newer*
/// build of Aletheia than itself (e.g. user downgraded the app).
pub const CURRENT_VERSION: i64 = MIGRATIONS[MIGRATIONS.len() - 1].0;

pub fn run(conn: &Connection) -> StorageResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        );",
    )?;

    let applied: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    if applied > CURRENT_VERSION {
        return Err(crate::error::StorageError::SchemaTooNew {
            found: applied,
            supported: CURRENT_VERSION,
        });
    }

    for &(version, sql) in MIGRATIONS {
        if version <= applied {
            continue;
        }
        log::info!("applying migration {version}");
        // Apply the migration and record it atomically: if anything fails,
        // nothing is left half-created (which would make the next launch
        // fail with "table ... already exists").
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            rusqlite::params![version, chrono::Utc::now().to_rfc3339()],
        )?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_database_ends_up_at_current_version() {
        let conn = Connection::open_in_memory().unwrap();
        run(&conn).unwrap();
        let v: i64 = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, CURRENT_VERSION);
    }

    #[test]
    fn running_twice_is_a_no_op() {
        let conn = Connection::open_in_memory().unwrap();
        run(&conn).unwrap();
        run(&conn).unwrap(); // must not error on "table already exists"
    }
}

//! Full-text search over notes using SQLite's FTS5 index.
//!
//! The editor's in-document find/replace engine lives in `aletheia-ui`;
//! this module is the separate, database-backed search used by the note list.
//! `notes_fts` is an external-content FTS5 table maintained by triggers on
//! `notes` (see `migrations/0003_fts_external_content.sql`).

use crate::error::StorageResult;
use aletheia_core::NoteId;
use rusqlite::{params, Connection};

/// One note returned by a full-text search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    /// Identifier of the matching note.
    pub note_id: NoteId,
    /// Note title, available without a second lookup.
    pub title: String,
    /// A short plain-text excerpt from the matching title or body.
    pub snippet: String,
}

/// Search note titles and bodies using FTS5, with prefix matching on each
/// whitespace-delimited query term.
///
/// User input is converted into quoted FTS5 phrases and passed as a bound SQL
/// parameter. This prevents FTS operators and quotes in the input from
/// changing the query structure. Terms are ANDed, so every term must match.
/// Empty or punctuation-only queries return no results.
pub(crate) fn query(
    conn: &Connection,
    user_query: &str,
    limit: usize,
) -> StorageResult<Vec<SearchHit>> {
    if limit == 0 {
        return Ok(Vec::new());
    }

    let Some(match_query) = make_match_query(user_query) else {
        return Ok(Vec::new());
    };

    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT notes.id,
                notes.title,
                snippet(notes_fts, -1, '', '', ' … ', 24) AS snippet
         FROM notes_fts
         JOIN notes ON notes.rowid = notes_fts.rowid
         WHERE notes_fts MATCH ?1
         ORDER BY bm25(notes_fts, 8.0, 1.0) ASC, notes.updated_at DESC
         LIMIT ?2",
    )?;

    let rows = stmt.query_map(params![match_query, limit], |row| {
        let raw_id: String = row.get(0)?;
        let note_id = raw_id.parse::<NoteId>().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;

        Ok(SearchHit {
            note_id,
            title: row.get(1)?,
            snippet: row.get(2)?,
        })
    })?;

    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Convert ordinary user text into a safe FTS5 MATCH expression.
///
/// Quoting each term prevents inputs such as `OR`, `NEAR(...)`, or embedded
/// quotes from being interpreted as FTS syntax. Doubling embedded quotes is
/// the escaping mechanism defined by FTS5. Appending `*` outside the closing
/// quote enables prefix matching (`"hel"*` matches `hello`).
fn make_match_query(user_query: &str) -> Option<String> {
    let terms: Vec<String> = user_query
        .split_whitespace()
        .filter(|term| term.chars().any(char::is_alphanumeric))
        .map(|term| format!("\"{}\"*", term.replace('"', "\"\"")))
        .collect();

    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use aletheia_core::Note;

    fn save_note(store: &Store, title: &str, body: &str) -> Note {
        let mut note = Note::new(title, None);
        note.set_body(body);
        store.save_note(&note).unwrap();
        note
    }

    #[test]
    fn makes_prefix_terms_and_ands_them() {
        assert_eq!(
            make_match_query("hel wor"),
            Some("\"hel\"* AND \"wor\"*".to_string())
        );
    }

    #[test]
    fn ignores_empty_and_punctuation_only_queries() {
        assert_eq!(make_match_query("  \t\n "), None);
        assert_eq!(make_match_query("... !!! ---"), None);
    }

    #[test]
    fn safely_quotes_fts_operators_and_embedded_quotes() {
        assert_eq!(
            make_match_query("OR \"hello\""),
            Some("\"OR\"* AND \"\"\"hello\"\"\"*".to_string())
        );
    }

    #[test]
    fn searches_titles_and_bodies_with_prefix_matching() {
        let store = Store::open_in_memory().unwrap();
        let title_match = save_note(&store, "Helium research", "periodic table");
        let body_match = save_note(&store, "Chemistry", "A helpful overview of helium.");
        let no_match = save_note(&store, "History", "The Roman republic.");

        let hits = store.search("hel", 20).unwrap();
        let ids: Vec<NoteId> = hits.iter().map(|hit| hit.note_id).collect();

        assert_eq!(hits.len(), 2);
        assert!(ids.contains(&title_match.id));
        assert!(ids.contains(&body_match.id));
        assert!(!ids.contains(&no_match.id));
        assert!(hits.iter().all(|hit| !hit.snippet.is_empty()));
    }

    #[test]
    fn every_query_term_must_match_but_terms_can_match_different_columns() {
        let store = Store::open_in_memory().unwrap();
        let matching = save_note(&store, "Project Apollo", "mission planning");
        let partial = save_note(&store, "Project Artemis", "lunar mission planning");

        let hits = store.search("apollo plan", 20).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note_id, matching.id);
        assert_ne!(hits[0].note_id, partial.id);
    }

    #[test]
    fn treats_user_supplied_fts_operators_as_literal_terms() {
        let store = Store::open_in_memory().unwrap();
        let literal = save_note(&store, "OR operator", "A note about query syntax.");
        let unrelated = save_note(&store, "Other note", "Nothing relevant here.");

        let hits = store.search("OR", 20).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note_id, literal.id);
        assert_ne!(hits[0].note_id, unrelated.id);
    }

    #[test]
    fn respects_limit_and_zero_limit() {
        let store = Store::open_in_memory().unwrap();
        save_note(&store, "Alpha one", "shared keyword");
        save_note(&store, "Alpha two", "shared keyword");
        save_note(&store, "Alpha three", "shared keyword");

        assert_eq!(store.search("shared", 2).unwrap().len(), 2);
        assert!(store.search("shared", 0).unwrap().is_empty());
    }

    #[test]
    fn fts_triggers_track_note_updates_and_deletes() {
        let store = Store::open_in_memory().unwrap();
        let mut note = save_note(&store, "Before update", "old searchable phrase");

        assert_eq!(store.search("old", 10).unwrap().len(), 1);
        note.title = "After update".to_string();
        note.set_body("new searchable phrase");
        store.save_note(&note).unwrap();

        assert!(store.search("old", 10).unwrap().is_empty());
        assert_eq!(store.search("new", 10).unwrap()[0].note_id, note.id);

        store.delete_note(note.id).unwrap();
        assert!(store.search("new", 10).unwrap().is_empty());
    }
}

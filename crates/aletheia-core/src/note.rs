//! The [`Note`] entity.

use crate::ids::{NoteId, NotebookId, TagId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A single note. The `body` is the raw source text the user typed —
/// Markdown with a few inline-HTML escape hatches allowed (see
/// `aletheia-markdown`). Aletheia never stores a pre-rendered form; the
/// buffer in `aletheia-render-gtk` re-renders from `body` on load / on edit,
/// which is what lets "View Mode" vs. the raw source stay perfectly in sync
/// and is why the editor can be as fast as a plain `GtkTextView` with tags
/// applied, rather than a full embedded web renderer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: NoteId,

    /// The notebook (folder) this note lives in. `None` means the note is
    /// unfiled; it won't show under "Quick Access" unless also `pinned`,
    /// but is still reachable by search or by filing it into a notebook.
    pub notebook_id: Option<NotebookId>,

    pub title: String,

    /// Raw Markdown(+HTML) source. This is the single source of truth.
    pub body: String,

    pub tags: BTreeSet<TagId>,

    pub pinned: bool,
    pub favorite: bool,

    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,

    /// Manual sort order within its notebook (lower sorts first), used when
    /// the user drags notes around rather than relying purely on
    /// updated_at. `None` means "use updated_at descending", which is the
    /// list's default sort (see the `4d ago` / `6d ago` / `just now`
    /// timestamps in the note list in the reference screenshot).
    pub manual_order: Option<i64>,
}

impl Note {
    /// Construct a brand-new, empty note ready to be inserted into storage.
    /// `aletheia-storage` is responsible for actually persisting it; this
    /// just builds the in-memory value with sensible defaults (new random
    /// id, timestamps set to "now", everything else empty/false).
    pub fn new(title: impl Into<String>, notebook_id: Option<NotebookId>) -> Self {
        let now = Utc::now();
        Self {
            id: NoteId::new(),
            notebook_id,
            title: title.into(),
            body: String::new(),
            tags: BTreeSet::new(),
            pinned: false,
            favorite: false,
            created_at: now,
            updated_at: now,
            manual_order: None,
        }
    }

    /// Replace the body text, bumping `updated_at`. Centralised here so
    /// every call site (editor autosave, import, undo) updates the
    /// timestamp consistently instead of each one remembering to.
    pub fn set_body(&mut self, body: impl Into<String>) {
        self.body = body.into();
        self.touch();
    }

    pub fn rename(&mut self, title: impl Into<String>) {
        self.title = title.into();
        self.touch();
    }

    pub fn touch(&mut self) {
        self.updated_at = Utc::now();
    }

    pub fn add_tag(&mut self, tag: TagId) {
        if self.tags.insert(tag) {
            self.touch();
        }
    }

    pub fn remove_tag(&mut self, tag: TagId) {
        if self.tags.remove(&tag) {
            self.touch();
        }
    }

    /// A short plain-text preview of the body, suitable for the note list's
    /// secondary line (not currently shown in the reference screenshot's
    /// list, which shows title + relative time only, but kept because most
    /// note apps grow this feature and the list widget should support it).
    /// Strips the cheap Markdown noise (`#`, `*`, backticks) rather than
    /// doing a full parse, since this runs for every row in the list.
    pub fn preview(&self, max_chars: usize) -> String {
        let plain: String = self
            .body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .filter(|c| !matches!(c, '#' | '*' | '`' | '_' | '>'))
            .collect();
        let trimmed = plain.trim();
        if trimmed.chars().count() > max_chars {
            let truncated: String = trimmed.chars().take(max_chars).collect();
            format!("{truncated}…")
        } else {
            trimmed.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_note_has_matching_created_and_updated_timestamps() {
        let n = Note::new("Untitled", None);
        assert_eq!(n.created_at, n.updated_at);
        assert_eq!(n.title, "Untitled");
        assert!(n.body.is_empty());
    }

    #[test]
    fn set_body_bumps_updated_at() {
        let mut n = Note::new("x", None);
        let before = n.updated_at;
        std::thread::sleep(std::time::Duration::from_millis(2));
        n.set_body("# Hello");
        assert!(n.updated_at >= before);
        assert_eq!(n.body, "# Hello");
    }

    #[test]
    fn preview_strips_markdown_noise_and_truncates() {
        let mut n = Note::new("x", None);
        n.body = "## **Heading** with _stuff_ and a very long line of text here".to_string();
        let p = n.preview(10);
        assert!(p.chars().count() <= 11); // 10 + ellipsis
        assert!(!p.contains('#'));
        assert!(!p.contains('*'));
    }
}

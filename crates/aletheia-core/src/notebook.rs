//! The [`Notebook`] entity — a folder in the sidebar tree.
//!
//! Looking at the reference screenshot's sidebar:
//! ```text
//! Gen
//! GS-I
//!   Arts
//! Help
//! NCERT
//!   Arts
//!   Geography
//!     Environmental
//!     Physical
//!     Politics
//!   History
//!     Indian History
//!     World History
//! notes-md
//! Prompts
//! TIMETABLE
//! ```
//! That's an arbitrarily-nested tree. A `Notebook` only stores its own
//! `parent_id`; the tree itself (children-of lookups, cycle detection) is
//! built by [`crate::workspace::Workspace`], which is the thing that
//! actually owns the full collection and can answer "what are the children
//! of X" in O(1) instead of each `Notebook` trying to track that itself.

use crate::ids::NotebookId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notebook {
    pub id: NotebookId,
    pub parent_id: Option<NotebookId>,
    pub name: String,

    /// Sidebar expand/collapse state. Persisted so the tree looks the same
    /// next launch (the screenshot shows `GS-I`, `NCERT`, `Geography` and
    /// `History` expanded via the chevrons).
    pub expanded: bool,

    /// Manual ordering among siblings (drag-to-reorder in the sidebar).
    pub sort_order: i64,

    /// Icon override. `None` uses the default folder icon
    /// (`helix-icons/svg/folder.svg`); notebooks can instead reference e.g.
    /// an emoji or a named icon from the icon pack, matching the little
    /// non-folder glyph next to "Help" in the screenshot.
    pub icon: Option<String>,
}

impl Notebook {
    pub fn new(name: impl Into<String>, parent_id: Option<NotebookId>) -> Self {
        Self {
            id: NotebookId::new(),
            parent_id,
            name: name.into(),
            expanded: false,
            sort_order: 0,
            icon: None,
        }
    }

    pub fn is_root(&self) -> bool {
        self.parent_id.is_none()
    }
}

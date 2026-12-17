//! Domain-level errors.
//!
//! These represent violations of invariants that the *domain model* cares
//! about (e.g. cycles in the notebook tree). I/O errors (SQLite, filesystem)
//! belong to `aletheia-storage::StorageError`, which wraps `CoreError` where
//! relevant rather than the other way around — keeps the dependency arrow
//! pointing the same direction as the rest of the crate graph.

use crate::ids::{NotebookId, TagId};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("notebook {0} not found")]
    NotebookNotFound(NotebookId),

    #[error("note {0} not found")]
    NoteNotFound(crate::ids::NoteId),

    #[error("tag {0} not found")]
    TagNotFound(TagId),

    #[error("moving notebook {child} under {new_parent} would create a cycle")]
    NotebookCycle {
        child: NotebookId,
        new_parent: NotebookId,
    },

    #[error("a notebook cannot be its own parent ({0})")]
    NotebookSelfParent(NotebookId),

    #[error("title must not be empty")]
    EmptyTitle,
}

pub type CoreResult<T> = Result<T, CoreError>;

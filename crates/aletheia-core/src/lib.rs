//! # aletheia-core
//!
//! The core domain model of Aletheia. This crate defines what a *Note*, a
//! *Notebook* and a *Tag* are, and how they relate to one another, with
//! **zero** dependency on GTK, SQLite, or any I/O. That is a deliberate
//! architectural boundary:
//!
//! - It means the data model can be unit tested in milliseconds without a
//!   display server or a database file.
//! - It means `aletheia-storage` (SQLite) and `aletheia-render-gtk` /
//!   `aletheia-ui` (GTK4) both depend *on* this crate, but this crate never
//!   depends on them. If that ever stops being true, something has gone
//!   wrong with the architecture — see `ARCHITECTURE.md` at the repo root.
//!
//! ## Module map
//! - [`ids`] — newtype wrappers around [`uuid::Uuid`] so a `NoteId` can never
//!   be accidentally passed where a `NotebookId` is expected (the compiler
//!   catches it).
//! - [`note`] — the [`note::Note`] struct and its metadata.
//! - [`notebook`] — the [`notebook::Notebook`] struct; notebooks form a tree
//!   (see the sidebar in the reference screenshot: `Gen`, `GS-I > Arts`,
//!   `NCERT > Arts`, etc. are nested notebooks).
//! - [`tag`] — free-form tags, independent of the notebook tree.
//! - [`workspace`] — an in-memory aggregate ([`workspace::Workspace`]) that
//!   holds the whole note/notebook/tag graph and answers queries like
//!   "children of notebook X" or "notes with tag Y". `aletheia-storage` is
//!   responsible for loading a `Workspace` from disk and persisting changes
//!   back; this crate only describes the shape of the data.
//! - [`error`] — shared error type for domain-level invariant violations
//!   (e.g. "a notebook cannot be its own ancestor").
//!
//! ## Status (see HANDOFF.md for the authoritative, up to date status)
//! Implemented: ids, Note, Notebook (tree ops), Tag, Workspace in-memory
//! index with CRUD + basic queries, ordering/pinning. Not yet implemented:
//! attachments/embedded images, note links / backlinks graph (`[[wiki
//! links]]`), undo/redo history (that lives at the editor-buffer level in
//! `aletheia-render-gtk`, not here).

pub mod error;
pub mod ids;
pub mod note;
pub mod notebook;
pub mod tag;
pub mod workspace;

pub use error::{CoreError, CoreResult};
pub use ids::{NoteId, NotebookId, TagId};
pub use note::Note;
pub use notebook::{Notebook, NotebookKind};
pub use tag::Tag;
pub use workspace::Workspace;

//! # aletheia-storage
//!
//! SQLite persistence for Aletheia. This crate is the *only* place in the
//! whole workspace that talks to `rusqlite`; `aletheia-ui` and
//! `aletheia-app` only ever see [`Store`] and `aletheia-core` types.
//!
//! ## Design
//! - **Single file, single connection, `Mutex`-guarded.** Aletheia is a
//!   single-user desktop app editing one workspace at a time — there is no
//!   need for a connection pool (`r2d2` is listed in the workspace
//!   dependencies for exactly this crate to adopt *if* a future feature
//!   needs concurrent readers, e.g. a background full-text-index rebuild;
//!   until then a `Mutex<Connection>` is simpler and SQLite's `WAL` journal
//!   mode makes a single writer plenty fast for notes-app write volumes).
//! - **The database is a cache/durable copy of an in-memory
//!   `aletheia_core::Workspace`, not the live model.** [`Store::load_workspace`]
//!   reads everything into a `Workspace` once at startup; the UI mutates
//!   that in-memory `Workspace` and calls the narrow `save_*` methods on
//!   [`Store`] to persist individual changes (e.g. after each edit,
//!   debounced). This keeps the hot path (typing in the editor) touching
//!   only Rust structs, with SQLite writes happening on a debounce timer
//!   rather than per keystroke — see `aletheia-ui`'s autosave controller
//!   (not yet implemented, tracked in HANDOFF.md).
//! - **Migrations are plain numbered `.sql` files** under `src/migrations/`,
//!   embedded with `include_str!` and applied in order, tracked in a
//!   `schema_migrations` table. See [`migrations`] for how to add one.
//! - **Full text search** uses SQLite's built-in FTS5 virtual table,
//!   kept in sync via triggers defined in the schema itself (not Rust code)
//!   so it can never drift from the real data.
//!
//! ## Entry point
//! ```no_run
//! use aletheia_storage::Store;
//!
//! let store = Store::open("/path/to/aletheia.db").expect("open db");
//! let workspace = store.load_workspace().expect("load workspace");
//! ```

mod db;
pub mod error;
mod migrations;
pub mod repository;
pub mod search;

pub use db::Store;
pub use error::{StorageError, StorageResult};
pub use search::SearchHit;

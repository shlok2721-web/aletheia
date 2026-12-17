//! Thin per-table CRUD. Each submodule owns exactly one table's SQL so the
//! mapping between `aletheia_core` structs and SQL rows lives in one place
//! per entity. Nothing here knows about `Workspace` — that composition
//! happens in `db.rs::Store::load_workspace`.

pub mod notebooks;
pub mod notes;
pub mod tags;

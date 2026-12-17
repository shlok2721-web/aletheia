use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("domain error: {0}")]
    Core(#[from] aletheia_core::CoreError),

    #[error("malformed row in `{table}`: {detail}")]
    MalformedRow { table: &'static str, detail: String },

    #[error("database is newer (schema version {found}) than this build of Aletheia supports (max {supported}); please update the app")]
    SchemaTooNew { found: i64, supported: i64 },
}

pub type StorageResult<T> = Result<T, StorageError>;

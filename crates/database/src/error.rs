use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("failed to create database directory {path}: {source}", path = path.display())]
    CreateDirectory {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to serialize column data: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("invalid value {value:?} in column {column}")]
    InvalidColumnValue { column: &'static str, value: String },
}

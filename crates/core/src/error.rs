use thiserror::Error;

/// Errors exposed by the storage engine.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// An operating system operation failed.
    #[error("filesystem operation failed: {0}")]
    Io(#[from] std::io::Error),
    /// A database operation failed.
    #[error("metadata operation failed: {0}")]
    Database(#[from] rusqlite::Error),
    /// An input does not satisfy the storage contract.
    #[error("invalid input: {0}")]
    Invalid(String),
    /// The requested entry does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The destination is already occupied.
    #[error("destination already exists: {0}")]
    Conflict(String),
    /// A queued upload no longer matches its source.
    #[error(
        "source changed since enqueue; restore the original source or cancel and enqueue again"
    )]
    SourceChanged,
    /// Stored data does not match its committed digest.
    #[error("integrity check failed: {0}")]
    Integrity(String),
    /// Another process owns this repository.
    #[error("repository is in use by another process")]
    Busy,
}

/// Result returned by storage operations.
pub type Result<T> = std::result::Result<T, Error>;

//! Crate error taxonomy.

use thiserror::Error;

/// Errors of the storage crate.
#[derive(Debug, Error)]
pub enum Error {
    /// The requested chat does not exist.
    #[error("chat not found")]
    ChatNotFound,
    /// The requested project does not exist.
    #[error("project not found")]
    ProjectNotFound,
    /// The requested message does not exist.
    #[error("message not found")]
    MessageNotFound,
    /// Input validation failed (field path + non-secret reason).
    #[error("validation failed: {0}")]
    Validation(String),
    /// A unique field conflicts with an existing row.
    #[error("conflict: {0}")]
    Conflict(String),
    /// The requested record id does not exist.
    #[error("record not found: {0}")]
    NotFound(String),
    /// A stored value could not be decoded.
    #[error("decode failed: {0}")]
    Decode(String),
    /// The storage engine reported a failure.
    #[error("engine error: {0}")]
    Engine(String),
}

impl From<tessarikv::Error> for Error {
    fn from(error: tessarikv::Error) -> Self {
        Self::Engine(format!("{} ({:?})", error.code(), error.category()))
    }
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;

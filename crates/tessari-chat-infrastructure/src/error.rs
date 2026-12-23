//! Crate error taxonomy.

use thiserror::Error;

/// Errors of the infrastructure crate.
#[derive(Debug, Error)]
pub enum Error {
    /// An external request failed.
    #[error("http error: {0}")]
    Http(String),
    /// A managed process failed.
    #[error("process error: {0}")]
    Process(String),
    /// A local file operation failed.
    #[error("io error: {0}")]
    Io(String),
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;

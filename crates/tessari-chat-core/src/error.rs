//! Crate error taxonomy.

use thiserror::Error;

/// Errors of the core crate.
#[derive(Debug, Error)]
pub enum Error {
    /// A caller-provided value violated a domain rule.
    #[error("validation failed: {0}")]
    Validation(&'static str),
    /// The requested chat does not exist.
    #[error("chat not found")]
    ChatNotFound,
    /// The engine failed to produce a response.
    #[error("engine error: {0}")]
    Engine(String),
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;

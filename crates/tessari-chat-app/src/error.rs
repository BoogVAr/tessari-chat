//! Crate error taxonomy.

use thiserror::Error;

/// Errors of the composition root.
#[derive(Debug, Error)]
pub enum Error {
    /// Placeholder variant until the first concrete error category lands.
    #[error("not implemented")]
    NotImplemented,
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;

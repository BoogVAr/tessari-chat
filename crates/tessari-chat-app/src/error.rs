//! Crate error taxonomy.

use thiserror::Error;

/// Errors of the composition root.
#[derive(Debug, Error)]
pub enum Error {
    /// The home directory could not be resolved (needed for the default data root).
    #[error("home directory not found")]
    NoHome,
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;

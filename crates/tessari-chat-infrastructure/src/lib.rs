//! tessari-chat infrastructure: external clients and managed sidecars. No domain logic.

mod error;

pub mod engines;
pub mod hf;
pub mod models_discovery;
pub mod skills;

pub use error::{Error, Result};

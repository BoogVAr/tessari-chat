//! tessari-chat infrastructure: external clients and managed sidecars. No domain logic.

mod error;

pub mod engines;
pub mod gguf_meta;
pub mod hf;
pub mod mcp;
pub mod models_discovery;
pub mod server;
pub mod skills;
pub mod tools;

pub use error::{Error, Result};

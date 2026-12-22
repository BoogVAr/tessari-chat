//! tessari-chat storage: domain-first persistence behind services.

mod error;
mod storage;

pub mod chats;
pub mod settings;

pub use error::{Error, Result};
pub use storage::Storage;

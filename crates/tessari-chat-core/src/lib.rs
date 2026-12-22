//! tessari-chat core: domain model and engine boundary. No I/O lives here.

mod error;

pub mod chats;
pub mod engines;

pub use error::{Error, Result};

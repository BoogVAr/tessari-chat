//! Chat domain: conversation aggregate and message model.

mod chat;
mod message;

pub use chat::{Chat, UNTITLED_CHAT};
pub use message::{ChatMessage, Role};

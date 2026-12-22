//! Chat domain: conversation aggregate and message model.

mod chat;
mod message;
mod project;

pub use chat::{Chat, UNTITLED_CHAT};
pub use message::{ChatMessage, Role};
pub use project::ChatProject;

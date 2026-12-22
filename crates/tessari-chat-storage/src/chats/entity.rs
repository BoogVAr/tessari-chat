//! DB row representations (exact copies of what is stored).

use serde::{Deserialize, Serialize};

/// Stored chat row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ChatEntity {
    /// Chat id (uuid string).
    pub id: String,
    /// Display title.
    pub title: String,
    /// Creation time (unix millis).
    pub created_at_millis: i64,
    /// Last update time (unix millis).
    pub updated_at_millis: i64,
}

/// Stored message row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MessageEntity {
    /// Message id (uuid string).
    pub id: String,
    /// Owning chat id (uuid string).
    pub chat_id: String,
    /// Author role (`user` / `assistant` / `system`).
    pub role: String,
    /// Message body.
    pub content: String,
    /// Creation time (unix millis).
    pub created_at_millis: i64,
}

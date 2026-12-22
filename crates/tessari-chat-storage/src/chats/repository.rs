//! Chat repository trait (crate-internal; services are the public API).

use async_trait::async_trait;

use super::{ChatEntity, MessageEntity};
use crate::Result;

/// Persistence operations for chats and messages.
#[async_trait]
pub(crate) trait ChatRepository: Send + Sync {
    /// Inserts or replaces a chat row.
    async fn save_chat(&self, chat: &ChatEntity) -> Result<()>;

    /// Loads a chat row.
    async fn get_chat(&self, id: &str) -> Result<Option<ChatEntity>>;

    /// Lists all chat rows (unordered; the service sorts).
    async fn list_chats(&self) -> Result<Vec<ChatEntity>>;

    /// Appends a message row.
    async fn append_message(&self, message: &MessageEntity) -> Result<()>;

    /// Deletes a chat row together with all of its message rows.
    async fn delete_chat(&self, chat_id: &str) -> Result<()>;

    /// Lists message rows of a chat in storage (insertion) order.
    async fn list_messages(&self, chat_id: &str) -> Result<Vec<MessageEntity>>;
}

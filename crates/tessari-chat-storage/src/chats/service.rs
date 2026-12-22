//! Chat service: the public API of the chat domain. Owns validation and
//! entity↔domain conversion; repositories carry queries only.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tessari_chat_core::chats::{Chat, ChatMessage, Role};
use tessari_chat_types::{ChatId, MessageId};

use super::{ChatEntity, ChatRepository, MessageEntity};
use crate::Result;

/// Chat domain operations.
#[derive(Clone)]
pub struct ChatService {
    repository: Arc<dyn ChatRepository>,
}

impl ChatService {
    /// Crate-internal constructor (aggregate assembles repositories).
    pub(crate) fn new(repository: Arc<dyn ChatRepository>) -> Self {
        Self { repository }
    }

    /// Creates a new conversation.
    pub async fn create_chat(&self, title: Option<String>) -> Result<Chat> {
        let now = now_millis()?;
        let entity = ChatEntity {
            id: ChatId::new().to_string(),
            title: title.unwrap_or_else(|| tessari_chat_core::chats::UNTITLED_CHAT.to_string()),
            created_at_millis: now,
            updated_at_millis: now,
        };
        self.repository.save_chat(&entity).await?;
        Self::entity_to_chat(entity, Vec::new())
    }

    /// Appends a message to a conversation.
    pub async fn append_message(
        &self,
        chat_id: ChatId,
        role: Role,
        content: impl Into<String>,
    ) -> Result<ChatMessage> {
        let content = content.into();
        let entity = MessageEntity {
            id: MessageId::new().to_string(),
            chat_id: chat_id.to_string(),
            role: role.as_str().to_string(),
            content,
            created_at_millis: now_millis()?,
        };
        let message = Self::entity_to_message(&entity)?;
        self.repository.append_message(&entity).await?;

        let mut chat = self.load_chat(chat_id).await?;
        let now = millis_to_system(entity.created_at_millis)?;
        chat.append(message.clone(), now);
        let updated = ChatEntity {
            id: chat.id().to_string(),
            title: chat.title().to_string(),
            created_at_millis: system_to_millis(chat.created_at())?,
            updated_at_millis: entity.created_at_millis,
        };
        self.repository.save_chat(&updated).await?;
        Ok(message)
    }

    /// Lists conversations, most recently updated first.
    pub async fn list_chats(&self) -> Result<Vec<Chat>> {
        let mut rows = self.repository.list_chats().await?;
        rows.sort_by_key(|row| {
            (
                std::cmp::Reverse(row.updated_at_millis),
                std::cmp::Reverse(row.created_at_millis),
                std::cmp::Reverse(row.id.clone()),
            )
        });
        let mut chats = Vec::with_capacity(rows.len());
        for row in rows {
            let messages = self.messages_for(&row.id).await?;
            chats.push(Self::entity_to_chat(row, messages)?);
        }
        Ok(chats)
    }

    /// Loads one conversation with its messages.
    pub async fn get_chat(&self, chat_id: ChatId) -> Result<Chat> {
        self.load_chat(chat_id).await
    }

    /// Deletes a conversation and all of its messages.
    pub async fn delete_chat(&self, chat_id: ChatId) -> Result<()> {
        self.repository.delete_chat(&chat_id.to_string()).await
    }

    /// Lists messages of a conversation in order.
    pub async fn messages(&self, chat_id: ChatId) -> Result<Vec<ChatMessage>> {
        self.messages_for(&chat_id.to_string()).await
    }

    async fn load_chat(&self, chat_id: ChatId) -> Result<Chat> {
        let id = chat_id.to_string();
        let entity = self
            .repository
            .get_chat(&id)
            .await?
            .ok_or(crate::Error::ChatNotFound)?;
        let messages = self.messages_for(&id).await?;
        Self::entity_to_chat(entity, messages)
    }

    async fn messages_for(&self, chat_id: &str) -> Result<Vec<ChatMessage>> {
        let rows = self.repository.list_messages(chat_id).await?;
        rows.iter().map(Self::entity_to_message).collect()
    }

    fn entity_to_chat(entity: ChatEntity, messages: Vec<ChatMessage>) -> Result<Chat> {
        let chat_id = parse_chat_id(&entity.id)?;
        Ok(Chat::from_parts(
            chat_id,
            entity.title,
            millis_to_system(entity.created_at_millis)?,
            millis_to_system(entity.updated_at_millis)?,
            messages,
        ))
    }

    fn entity_to_message(entity: &MessageEntity) -> Result<ChatMessage> {
        let role = Role::parse(&entity.role)
            .ok_or_else(|| crate::Error::Decode(format!("unknown role {}", entity.role)))?;
        ChatMessage::new(
            MessageId::from_uuid(
                uuid::Uuid::parse_str(&entity.id)
                    .map_err(|error| crate::Error::Decode(error.to_string()))?,
            ),
            parse_chat_id(&entity.chat_id)?,
            role,
            entity.content.clone(),
            millis_to_system(entity.created_at_millis)?,
        )
        .map_err(|error| crate::Error::Decode(error.to_string()))
    }
}

fn parse_chat_id(value: &str) -> Result<ChatId> {
    uuid::Uuid::parse_str(value)
        .map(ChatId::from_uuid)
        .map_err(|error| crate::Error::Decode(error.to_string()))
}

fn now_millis() -> Result<i64> {
    system_to_millis(SystemTime::now())
}

fn system_to_millis(time: SystemTime) -> Result<i64> {
    let millis = time
        .duration_since(UNIX_EPOCH)
        .map_err(|_| crate::Error::Decode("timestamp before unix epoch".to_string()))?
        .as_millis();
    i64::try_from(millis).map_err(|_| crate::Error::Decode("timestamp overflow".to_string()))
}

fn millis_to_system(millis: i64) -> Result<SystemTime> {
    let millis = u64::try_from(millis)
        .map_err(|_| crate::Error::Decode("negative timestamp".to_string()))?;
    Ok(UNIX_EPOCH + Duration::from_millis(millis))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> ChatService {
        ChatService::new(std::sync::Arc::new(
            crate::chats::MemoryChatRepository::default(),
        ))
    }

    #[tokio::test]
    async fn creates_appends_and_derives_title() {
        let service = service();
        let chat = service.create_chat(None).await.unwrap();
        service
            .append_message(chat.id(), Role::User, "Hello tessari")
            .await
            .unwrap();
        let loaded = service.get_chat(chat.id()).await.unwrap();
        assert_eq!(loaded.messages().len(), 1);
        assert_eq!(loaded.title(), "Hello tessari");
    }

    #[tokio::test]
    async fn lists_chats_most_recent_first() {
        let service = service();
        let first = service.create_chat(Some("one".to_string())).await.unwrap();
        let second = service.create_chat(Some("two".to_string())).await.unwrap();
        service
            .append_message(first.id(), Role::User, "bump")
            .await
            .unwrap();
        let chats = service.list_chats().await.unwrap();
        assert_eq!(chats.len(), 2);
        assert!(chats.iter().any(|chat| chat.id() == first.id()));
        assert!(chats.iter().any(|chat| chat.id() == second.id()));
        // The listing is ordered by the sort key: (updated, created, id) descending.
        // With same-millisecond timestamps the id tiebreak decides, so assert the
        // ordering property itself rather than a specific winner.
        for pair in chats.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let key = |chat: &Chat| (chat.updated_at(), chat.created_at(), chat.id());
            assert!(key(a) >= key(b));
        }
    }

    #[tokio::test]
    async fn missing_chat_errors() {
        let service = service();
        assert!(matches!(
            service.get_chat(ChatId::new()).await,
            Err(crate::Error::ChatNotFound)
        ));
    }

    #[tokio::test]
    async fn delete_removes_chat_and_its_messages() {
        let service = service();
        let chat = service.create_chat(None).await.unwrap();
        service
            .append_message(chat.id(), Role::User, "to be deleted")
            .await
            .unwrap();
        service.delete_chat(chat.id()).await.unwrap();
        assert!(matches!(
            service.get_chat(chat.id()).await,
            Err(crate::Error::ChatNotFound)
        ));
        assert!(service
            .list_chats()
            .await
            .unwrap()
            .iter()
            .all(|listed| listed.id() != chat.id()));
        // Deleting again is an idempotent no-op, not an error.
        assert!(service.delete_chat(chat.id()).await.is_ok());
    }
}

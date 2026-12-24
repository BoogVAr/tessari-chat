//! Chat message model.

use std::time::SystemTime;

use tessari_chat_types::{ChatId, MessageId};

/// Role of a message author.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Message written by the user.
    User,
    /// Message produced by the model.
    Assistant,
    /// System instruction shaping the conversation.
    System,
}

impl Role {
    /// Stable string representation (storage + wire format).
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::System => "system",
        }
    }

    /// Parses the stable string representation.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "user" => Some(Role::User),
            "assistant" => Some(Role::Assistant),
            "system" => Some(Role::System),
            _ => None,
        }
    }
}

/// A single message in a conversation.
#[derive(Debug, Clone)]
pub struct ChatMessage {
    id: MessageId,
    chat_id: ChatId,
    role: Role,
    content: String,
    created_at: SystemTime,
    attachment_path: Option<String>,
    attachments: Vec<String>,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    reasoning: Option<String>,
}

impl ChatMessage {
    /// Constructs a message (validation: non-empty content).
    pub fn new(
        id: MessageId,
        chat_id: ChatId,
        role: Role,
        content: impl Into<String>,
        created_at: SystemTime,
    ) -> crate::Result<Self> {
        let content = content.into();
        if content.trim().is_empty() {
            return Err(crate::Error::Validation("message content is empty"));
        }
        Ok(Self {
            id,
            chat_id,
            role,
            content,
            created_at,
            attachment_path: None,
            attachments: Vec::new(),
            prompt_tokens: None,
            completion_tokens: None,
            reasoning: None,
        })
    }

    /// Attaches a file/image path (drag & drop); builder style.
    pub fn with_attachment(mut self, path: impl Into<String>) -> Self {
        self.attachment_path = Some(path.into());
        self
    }

    /// Attaches several file/image paths; the first also fills the legacy
    /// single-attachment slot. Builder style.
    pub fn with_attachments(mut self, paths: Vec<String>) -> Self {
        self.attachment_path = paths.first().cloned();
        self.attachments = paths;
        self
    }

    /// Attached file/image path, when the message carries one (the first of
    /// [`Self::attachments`]).
    pub fn attachment_path(&self) -> Option<&str> {
        self.attachment_path.as_deref()
    }

    /// Every attached file/image path (empty when none).
    pub fn attachments(&self) -> Vec<String> {
        if self.attachments.is_empty() {
            return self.attachment_path.clone().into_iter().collect();
        }
        self.attachments.clone()
    }

    /// Records the token usage the engine reported for producing this
    /// message; builder style.
    pub fn with_usage(mut self, prompt_tokens: u64, completion_tokens: u64) -> Self {
        self.prompt_tokens = Some(prompt_tokens);
        self.completion_tokens = Some(completion_tokens);
        self
    }

    /// Prompt tokens the engine reported for this message, when known.
    pub fn prompt_tokens(&self) -> Option<u64> {
        self.prompt_tokens
    }

    /// Completion tokens the engine reported for this message, when known.
    pub fn completion_tokens(&self) -> Option<u64> {
        self.completion_tokens
    }

    /// Attaches model reasoning (thinking) text; builder style.
    pub fn with_reasoning(mut self, reasoning: impl Into<String>) -> Self {
        let text = reasoning.into();
        if !text.trim().is_empty() {
            self.reasoning = Some(text);
        }
        self
    }

    /// Model reasoning text attached to this message, when non-empty.
    pub fn reasoning(&self) -> Option<&str> {
        self.reasoning.as_deref()
    }

    /// Message id.
    pub fn id(&self) -> MessageId {
        self.id
    }

    /// Owning chat id.
    pub fn chat_id(&self) -> ChatId {
        self.chat_id
    }

    /// Author role.
    pub fn role(&self) -> Role {
        self.role
    }

    /// Message body.
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Creation timestamp.
    pub fn created_at(&self) -> SystemTime {
        self.created_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_content() {
        let result = ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::User,
            "   ",
            SystemTime::now(),
        );
        assert!(matches!(result, Err(crate::Error::Validation(_))));
    }

    #[test]
    fn usage_round_trips_through_builder() {
        let message = ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::Assistant,
            "answer",
            SystemTime::now(),
        )
        .unwrap()
        .with_usage(120, 34);
        assert_eq!(message.prompt_tokens(), Some(120));
        assert_eq!(message.completion_tokens(), Some(34));
        let fresh = ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::User,
            "question",
            SystemTime::now(),
        )
        .unwrap();
        assert_eq!(fresh.prompt_tokens(), None);
        assert_eq!(fresh.completion_tokens(), None);
    }

    #[test]
    fn reasoning_builder_stores_non_blank_and_drops_blank() {
        let m = ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::Assistant,
            "answer",
            SystemTime::now(),
        )
        .expect("valid")
        .with_reasoning("First inspect the workspace");
        assert_eq!(m.reasoning(), Some("First inspect the workspace"));
        let blank = ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::Assistant,
            "answer",
            SystemTime::now(),
        )
        .expect("valid")
        .with_reasoning("   \n  ");
        assert_eq!(blank.reasoning(), None);
    }

    #[test]
    fn role_round_trips_through_stable_string() {
        for role in [Role::User, Role::Assistant, Role::System] {
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
        assert_eq!(Role::parse("nope"), None);
    }
}

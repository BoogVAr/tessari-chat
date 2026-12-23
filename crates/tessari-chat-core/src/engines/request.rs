//! Request model handed to an engine.

use tessari_chat_types::{ChatId, EngineId};

use crate::chats::ChatMessage;

/// A tool the model may call, in OpenAI tools schema shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    /// Tool name.
    pub name: String,
    /// What the tool does (shown to the model).
    pub description: String,
    /// JSON-schema object string for the arguments.
    pub parameters_json: String,
}

/// A streaming chat completion request.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    /// Owning conversation (engines may use it for context caching).
    pub chat_id: ChatId,
    /// Engine instance to route to.
    pub engine: EngineId,
    /// Full message history, in order.
    pub messages: Vec<ChatMessage>,
    /// Model identifier within the engine (e.g. a GGUF filename or HF repo).
    pub model: String,
    /// Tools offered to the model (empty = plain completion).
    pub tools: Vec<ToolSpec>,
}

impl ChatRequest {
    /// Constructs a request (validation: non-empty message list and model).
    pub fn new(
        chat_id: ChatId,
        engine: EngineId,
        messages: Vec<ChatMessage>,
        model: impl Into<String>,
    ) -> crate::Result<Self> {
        if messages.is_empty() {
            return Err(crate::Error::Validation("request has no messages"));
        }
        let model = model.into();
        if model.trim().is_empty() {
            return Err(crate::Error::Validation("request has no model"));
        }
        Ok(Self {
            chat_id,
            engine,
            messages,
            model,
            tools: Vec::new(),
        })
    }

    /// Attaches the tool list (builder style).
    pub fn with_tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }
}

#[cfg(test)]
mod tests {
    use tessari_chat_types::MessageId;

    use crate::chats::{ChatMessage, Role};

    use super::*;

    fn message() -> ChatMessage {
        ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::User,
            "hi",
            std::time::SystemTime::now(),
        )
        .unwrap()
    }

    #[test]
    fn rejects_empty_messages_and_model() {
        assert!(ChatRequest::new(ChatId::new(), EngineId::new("e"), Vec::new(), "m").is_err());
        assert!(ChatRequest::new(ChatId::new(), EngineId::new("e"), vec![message()], " ").is_err());
    }
}

//! Fallback engine used until a real engine is configured.

use futures::stream::{self, BoxStream};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_core::Result;

/// Streams a single helpful message (no inference performed).
pub struct EchoEngine {
    message: String,
}

impl EchoEngine {
    /// Builds the fallback engine with a fixed notice.
    pub fn new(notice: impl Into<String>) -> Self {
        Self {
            message: notice.into(),
        }
    }
}

impl Engine for EchoEngine {
    fn stream_chat(&self, _request: ChatRequest) -> BoxStream<'_, Result<EngineEvent>> {
        let message = self.message.clone();
        let tokens = u64::try_from(message.split_whitespace().count()).unwrap_or(u64::MAX);
        Box::pin(stream::iter([
            Ok(EngineEvent::Token { delta: message }),
            Ok(EngineEvent::Usage {
                prompt_tokens: 0,
                completion_tokens: tokens,
                reasoning_tokens: 0,
            }),
            Ok(EngineEvent::Done),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;
    use tessari_chat_core::chats::{ChatMessage, Role};
    use tessari_chat_types::{ChatId, EngineId, MessageId};

    use super::*;

    #[tokio::test]
    async fn streams_notice_and_usage() {
        let engine = EchoEngine::new("configure an engine");
        let message = ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::User,
            "hi",
            std::time::SystemTime::now(),
        )
        .unwrap();
        let request =
            ChatRequest::new(ChatId::new(), EngineId::new("echo"), vec![message], "echo").unwrap();
        let events: Vec<_> = engine.stream_chat(request).collect().await;
        assert_eq!(events.len(), 3);
    }
}

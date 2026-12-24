//! Engine trait: the pluggable inference boundary.

use futures::stream::BoxStream;

use super::{ChatRequest, EngineEvent};
use crate::Result;

/// A pluggable inference backend.
///
/// Implementations live outside the core crate (sidecar managers or remote
/// clients in the infrastructure crate); the UI depends only on this trait.
pub trait Engine: Send + Sync {
    /// Streams completion events for a request.
    fn stream_chat(&self, request: ChatRequest) -> BoxStream<'_, Result<EngineEvent>>;

    /// The context window the engine runs with, when known.
    ///
    /// Default: unknown. Adapters that configure the window themselves
    /// (embedded runtimes) override this so the header can show capacity.
    fn context_window(&self) -> Option<u64> {
        None
    }

    /// Whether the running model route declares image input (`read_image` gate).
    ///
    /// Default `false`: only adapters that actually launch with image input enabled
    /// (for example a Strata run config with an active `vision` section) override this.
    fn supports_images(&self) -> bool {
        false
    }

    /// Stops the engine and releases its resources.
    ///
    /// Default: no-op (remote engines hold nothing to release). Managed
    /// sidecars override this to terminate their child process.
    fn shutdown(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

#[cfg(test)]
mod tests {
    use futures::stream::{self, StreamExt};

    use super::*;
    use tessari_chat_types::{ChatId, EngineId, MessageId};

    use crate::chats::{ChatMessage, Role};

    struct FakeEngine;

    impl Engine for FakeEngine {
        fn stream_chat(&self, _request: ChatRequest) -> BoxStream<'_, Result<EngineEvent>> {
            Box::pin(stream::iter([
                Ok(EngineEvent::Token {
                    delta: "hello".to_string(),
                }),
                Ok(EngineEvent::Usage {
                    prompt_tokens: 1,
                    completion_tokens: 1,
                    reasoning_tokens: 0,
                }),
                Ok(EngineEvent::Done),
            ]))
        }
    }

    #[tokio::test]
    async fn streams_events_in_order() {
        let message = ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            Role::User,
            "hi",
            std::time::SystemTime::now(),
        )
        .unwrap();
        let request =
            ChatRequest::new(ChatId::new(), EngineId::new("fake"), vec![message], "m").unwrap();
        let events: Vec<_> = FakeEngine.stream_chat(request).collect().await;
        assert_eq!(events.len(), 3);
        assert!(matches!(events[0], Ok(EngineEvent::Token { .. })));
        assert!(matches!(events[1], Ok(EngineEvent::Usage { .. })));
        assert!(matches!(events[2], Ok(EngineEvent::Done)));
    }
}

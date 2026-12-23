//! Streamed engine events.

/// Events produced while a chat completion streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    /// The next chunk of generated text.
    Token {
        /// Text delta.
        delta: String,
    },
    /// The next chunk of the model's reasoning (thinking) text.
    Reasoning {
        /// Reasoning delta.
        delta: String,
    },
    /// The model asked for a tool to run (emitted when the call is complete).
    ToolCall {
        /// Engine-side call id (fed back with the result).
        id: String,
        /// Tool name.
        name: String,
        /// Arguments as a JSON object string.
        arguments: String,
    },
    /// Final usage statistics.
    Usage {
        /// Tokens in the prompt.
        prompt_tokens: u64,
        /// Tokens generated.
        completion_tokens: u64,
    },
    /// Stream finished cleanly.
    Done,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_carries_token_counts() {
        let event = EngineEvent::Usage {
            prompt_tokens: 12,
            completion_tokens: 34,
        };
        match event {
            EngineEvent::Usage {
                prompt_tokens,
                completion_tokens,
            } => {
                assert_eq!(prompt_tokens, 12);
                assert_eq!(completion_tokens, 34);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}

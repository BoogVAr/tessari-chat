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
        /// Tokens generated (including reasoning, when the engine counts it).
        completion_tokens: u64,
        /// Tokens spent on reasoning/thinking inside the completion count —
        /// 0 when the engine does not break the completion down. Surfaced
        /// separately so the visible-token stats stay honest.
        reasoning_tokens: u64,
    },
    /// Terminal finish reason reported by the server (`stop`, `length`,
    /// `tool_calls`, ...), emitted once before `Done`.
    FinishReason {
        /// Raw wire finish reason.
        reason: String,
    },
    /// Unread-only or partial tool call is never executed (see `UnreadToolCall`).
    /// Live bounded preview of a tool call still streaming its arguments
    /// (latest-value snapshot, coalesced; final call arrives as `ToolCall`).
    ToolDraft {
        /// Tool call stream index (stable identity for replacing live rows).
        index: u64,
        /// Engine call id so far (may be empty early).
        id: String,
        /// Tool name so far.
        name: String,
        /// Target file path extracted so far.
        target: String,
        /// UTF-8 bytes of unescaped body argument so far.
        bytes: u64,
        /// Line count of unescaped body argument so far.
        lines: u64,
        /// Up to 3 readable trailing lines joined by newline (may be empty).
        tail: String,
    },
    /// Stream contained tool-call markup or arguments that could not be read
    /// completely; the caller must ask the model to rewrite the call instead
    /// of executing anything guessed.
    UnreadToolCall,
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
            reasoning_tokens: 7,
        };
        match event {
            EngineEvent::Usage {
                prompt_tokens,
                completion_tokens,
                reasoning_tokens,
            } => {
                assert_eq!(prompt_tokens, 12);
                assert_eq!(completion_tokens, 34);
                assert_eq!(reasoning_tokens, 7);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}

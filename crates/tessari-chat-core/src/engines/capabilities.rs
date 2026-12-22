//! Engine capability declarations (acceleration surface, GOAL-001 C10-C11).

/// A draft model paired with a main model for speculative decoding (MTP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrafterSpec {
    /// Model identifier of the drafter (GGUF filename or HF repo).
    pub model: String,
    /// How many tokens the drafter proposes per verification step.
    pub draft_tokens: u8,
}

/// What an engine supports beyond plain streaming chat.
#[derive(Debug, Clone, Default)]
pub struct EngineCapabilities {
    /// The engine can verify several draft-predicted tokens in one pass.
    pub speculative_decoding: bool,
    /// Optional drafter configuration in effect.
    pub drafter: Option<DrafterSpec>,
    /// Whether the context window size is configurable.
    pub configurable_context: bool,
}

/// App-level performance policy (computer-use modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PerformanceMode {
    /// Share the machine: capped engine threads (default).
    #[default]
    LeaveRoomForMyWork,
    /// Use all available resources.
    FullPerformance,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_conservative() {
        let caps = EngineCapabilities::default();
        assert!(!caps.speculative_decoding);
        assert!(caps.drafter.is_none());
        assert!(!caps.configurable_context);
        assert_eq!(
            PerformanceMode::default(),
            PerformanceMode::LeaveRoomForMyWork
        );
    }

    #[test]
    fn drafter_spec_round_trips() {
        let spec = DrafterSpec {
            model: "dflash-2.gguf".to_string(),
            draft_tokens: 8,
        };
        assert_eq!(spec.draft_tokens, 8);
    }
}

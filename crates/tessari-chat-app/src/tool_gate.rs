//! Pure execution-time tool gate and per-chat remembered approval set (W-HARDEN).

use std::collections::HashSet;

use tessari_chat_ui::ComposerMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolGateDecision {
    Run,
    NeedApproval,
    DenyChatOnly,
    DenyReadOnly,
    DenyCancelled,
}

impl ToolGateDecision {
    pub(crate) fn refusal_text(self) -> &'static str {
        match self {
            Self::Run | Self::NeedApproval => "",
            Self::DenyChatOnly => "error: tools are disabled in Chat only mode",
            Self::DenyReadOnly => "error: write tools are disabled in Read only mode",
            Self::DenyCancelled => "error: tool call aborted before dispatch",
        }
    }
}

pub(crate) fn decide_tool_gate(
    mode: ComposerMode,
    read_only: bool,
    remembered_for_chat: bool,
    cancelled: bool,
) -> ToolGateDecision {
    if cancelled {
        return ToolGateDecision::DenyCancelled;
    }
    match mode {
        ComposerMode::ChatOnly => ToolGateDecision::DenyChatOnly,
        ComposerMode::ReadOnly => {
            if read_only {
                ToolGateDecision::Run
            } else {
                ToolGateDecision::DenyReadOnly
            }
        }
        ComposerMode::Auto => ToolGateDecision::Run,
        ComposerMode::AskFirst => {
            if read_only || remembered_for_chat {
                ToolGateDecision::Run
            } else {
                ToolGateDecision::NeedApproval
            }
        }
    }
}

pub(crate) fn post_wait_decision(
    initial: ToolGateDecision,
    cancelled_now: bool,
) -> ToolGateDecision {
    if cancelled_now {
        ToolGateDecision::DenyCancelled
    } else {
        initial
    }
}

#[derive(Default)]
pub(crate) struct ApprovalMemory {
    by_chat: HashSet<(String, String)>,
}

impl ApprovalMemory {
    pub(crate) fn allow_for_chat(&mut self, chat_key: &str, tool: &str) {
        self.by_chat
            .insert((chat_key.to_string(), tool.to_string()));
    }

    pub(crate) fn record_decision(
        &mut self,
        chat_key: &str,
        tool: &str,
        allowed: bool,
        remember: bool,
    ) {
        if allowed && remember {
            self.allow_for_chat(chat_key, tool);
        }
    }

    pub(crate) fn allows(&self, chat_key: &str, tool: &str) -> bool {
        self.by_chat.iter().any(|(c, t)| c == chat_key && t == tool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_gate_mode_matrix_matches_strata_manual_decision() {
        // Ask first (Manual): read-only tools run without an approval card (strata-gate manualDecision returns null).
        assert_eq!(
            decide_tool_gate(ComposerMode::AskFirst, true, false, false),
            ToolGateDecision::Run,
            "read-only tools must not prompt in Ask first"
        );
        assert_eq!(
            decide_tool_gate(ComposerMode::AskFirst, false, false, false),
            ToolGateDecision::NeedApproval
        );
        assert_eq!(
            decide_tool_gate(ComposerMode::AskFirst, false, true, false),
            ToolGateDecision::Run
        );
        assert_eq!(
            decide_tool_gate(ComposerMode::ReadOnly, true, false, false),
            ToolGateDecision::Run
        );
        assert_eq!(
            decide_tool_gate(ComposerMode::ReadOnly, false, true, false),
            ToolGateDecision::DenyReadOnly,
            "Read only ignores remembered approvals for write tools"
        );
        assert_eq!(
            decide_tool_gate(ComposerMode::ChatOnly, true, true, false),
            ToolGateDecision::DenyChatOnly
        );
        assert_eq!(
            decide_tool_gate(ComposerMode::Auto, false, false, false),
            ToolGateDecision::Run
        );
        assert_eq!(
            decide_tool_gate(ComposerMode::Auto, false, true, true),
            ToolGateDecision::DenyCancelled
        );
        assert_eq!(
            ToolGateDecision::DenyReadOnly.refusal_text(),
            "error: write tools are disabled in Read only mode"
        );
        assert_eq!(
            ToolGateDecision::DenyChatOnly.refusal_text(),
            "error: tools are disabled in Chat only mode"
        );
        assert_eq!(
            ToolGateDecision::DenyCancelled.refusal_text(),
            "error: tool call aborted before dispatch"
        );
    }

    #[test]
    fn denial_is_never_remembered_even_with_remember_flag() {
        let mut mem = ApprovalMemory::default();
        mem.record_decision("chat-a", "write", false, true);
        assert!(
            !mem.allows("chat-a", "write"),
            "a denied call must never enter remember set"
        );
        mem.record_decision("chat-a", "write", true, true);
        assert!(mem.allows("chat-a", "write"));
    }

    #[test]
    fn cancel_during_approval_wait_overrides_prompt_result_with_aborted() {
        assert_eq!(
            post_wait_decision(ToolGateDecision::NeedApproval, true),
            ToolGateDecision::DenyCancelled,
            "Stop during approval prompt yields aborted-before-dispatch, not user-denied"
        );
        assert_eq!(
            post_wait_decision(ToolGateDecision::NeedApproval, false),
            ToolGateDecision::NeedApproval
        );
        assert_eq!(
            post_wait_decision(ToolGateDecision::Run, true),
            ToolGateDecision::DenyCancelled
        );
    }

    #[test]
    fn remembered_always_approval_is_scoped_per_chat() {
        let mut mem = ApprovalMemory::default();
        mem.allow_for_chat("chat-a", "bash");
        assert!(mem.allows("chat-a", "bash"));
        assert!(
            !mem.allows("chat-b", "bash"),
            "Always in chat-a must not leak to chat-b"
        );
        assert!(
            !mem.allows("chat-a", "write"),
            "Always for bash must not cover write"
        );
    }
}

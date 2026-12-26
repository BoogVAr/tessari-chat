//! Stream slice of `RootView` (pure code motion from `views/root.rs`).

use super::*;

pub(crate) fn stream_event_to_message(
    event: std::result::Result<StreamEvent, String>,
) -> (Message, bool) {
    match event {
        Ok(StreamEvent::Token(delta)) => (Message::ReplyToken { delta }, false),
        Ok(StreamEvent::Reasoning(delta)) => (Message::ReplyReasoning { delta }, false),
        Ok(StreamEvent::ToolApproval {
            id,
            name,
            arguments,
        }) => (
            Message::ToolApproval {
                id,
                name,
                arguments,
            },
            false,
        ),
        Ok(StreamEvent::TodoList(tasks)) => (Message::TodoList(tasks), false),
        Ok(StreamEvent::UserQuestion(prompt)) => (Message::UserQuestionReceived(prompt), false),
        Ok(StreamEvent::Usage {
            prompt_tokens,
            completion_tokens,
            reasoning_tokens,
        }) => (
            Message::ReplyUsage {
                prompt_tokens,
                completion_tokens,
                reasoning_tokens,
            },
            false,
        ),
        Ok(StreamEvent::Chat(chat)) => (Message::ChatUpserted(chat), false),
        Ok(StreamEvent::ToolCall {
            name,
            target,
            arguments,
        }) => (
            Message::ReplyTool {
                name,
                target,
                arguments,
            },
            false,
        ),
        Ok(StreamEvent::ToolFinished {
            name,
            output,
            failed,
        }) => (
            Message::ReplyToolFinished {
                name,
                output,
                failed,
            },
            false,
        ),
        Ok(StreamEvent::ToolDraft {
            index,
            name,
            target,
            bytes,
            lines,
            tail,
        }) => (
            Message::ReplyToolDraft {
                index,
                name,
                target,
                bytes,
                lines,
                tail,
            },
            false,
        ),
        Ok(StreamEvent::SupportedEfforts(levels)) => (Message::SupportedEfforts(levels), false),
        Ok(StreamEvent::ContextFill { used_pct, action }) => {
            (Message::ContextFill { used_pct, action }, false)
        }
        Ok(StreamEvent::PluginHookNotice(text)) => (Message::SkillStatusNotice(Some(text)), false),
        Err(error) => (Message::Error(error), true),
    }
}

//! Bridge from protocol converters to core ChatRequest / EngineEvent.

use std::time::SystemTime;

use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::Value;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, EngineEvent, ToolSpec};
use tessari_chat_types::{ChatId, EngineId, MessageId};

use super::error::{ServerError, ServerResult};

pub(super) fn make_chat_message(role: Role, content: String) -> ServerResult<ChatMessage> {
    ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        role,
        content,
        SystemTime::now(),
    )
    .map_err(|e| ServerError::Validation(e.to_string()))
}

pub(super) fn content_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CollectedReply {
    pub text: String,
    pub reasoning: String,
    pub calls: Vec<(String, String, String)>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub finish_reason: String,
}

pub fn build_chat_request(
    messages: Vec<ChatMessage>,
    tools: Vec<ToolSpec>,
    model_label: &str,
    engine_id: EngineId,
    chat_id: ChatId,
) -> ServerResult<ChatRequest> {
    let req = ChatRequest::new(chat_id, engine_id, messages, model_label)
        .map_err(|e| ServerError::Validation(e.to_string()))?;
    Ok(req.with_tools(tools))
}

pub async fn collect_engine_stream(
    mut stream: BoxStream<'_, tessari_chat_core::Result<EngineEvent>>,
) -> ServerResult<CollectedReply> {
    let mut out = CollectedReply::default();
    while let Some(ev) = stream.next().await {
        match ev {
            Ok(EngineEvent::Token { delta }) => out.text.push_str(&delta),
            Ok(EngineEvent::Reasoning { delta }) => out.reasoning.push_str(&delta),
            Ok(EngineEvent::ToolCall {
                id,
                name,
                arguments,
            }) => out.calls.push((id, name, arguments)),
            Ok(EngineEvent::Usage {
                prompt_tokens,
                completion_tokens,
                ..
            }) => {
                out.prompt_tokens = prompt_tokens;
                out.completion_tokens = completion_tokens;
            }
            Ok(EngineEvent::FinishReason { reason }) => out.finish_reason = reason,
            Ok(EngineEvent::Done) => break,
            Ok(EngineEvent::ToolDraft { .. }) => {}
            Ok(EngineEvent::UnreadToolCall) => {
                return Err(ServerError::Upstream(
                    "unreadable tool call from model".to_string(),
                ));
            }
            Err(e) => return Err(ServerError::Upstream(e.to_string())),
        }
    }
    if out.finish_reason.is_empty() {
        out.finish_reason = if out.calls.is_empty() {
            "stop".to_string()
        } else {
            "tool_calls".to_string()
        };
    }
    Ok(out)
}

//! OpenAI Responses API request/response/SSE shim.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tessari_chat_core::chats::Role;
use tessari_chat_core::engines::ToolSpec;

use crate::engines::encode_tool_turn_record;

use super::chat_bridge::{content_text, make_chat_message, CollectedReply};
use super::error::{ServerError, ServerResult};
use super::openai::ParsedChatRequest;

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Deserialize)]
struct ResponsesBody {
    #[serde(default)]
    instructions: Option<Value>,
    #[serde(default)]
    input: Option<Value>,
    #[serde(default)]
    stream: Option<bool>,
    #[serde(default)]
    tools: Option<Vec<Value>>,
}

fn item_role(item: &Value) -> Option<&str> {
    item.get("role").and_then(Value::as_str)
}

pub fn parse_responses_request(body: &[u8]) -> ServerResult<ParsedChatRequest> {
    let req: ResponsesBody =
        serde_json::from_slice(body).map_err(|e| ServerError::Validation(e.to_string()))?;
    let mut messages = Vec::new();
    let mut id_to_name: HashMap<String, String> = HashMap::new();
    if let Some(instr) = req.instructions {
        let text = if let Some(s) = instr.as_str() {
            s.to_string()
        } else {
            content_text(&instr)
        };
        if !text.trim().is_empty() {
            messages.push(make_chat_message(Role::System, text)?);
        }
    }
    let mut pending_calls: Vec<(String, String, String)> = Vec::new();
    let flush_calls = |messages: &mut Vec<tessari_chat_core::chats::ChatMessage>,
                       pending: &mut Vec<(String, String, String)>|
     -> ServerResult<()> {
        if !pending.is_empty() {
            let encoded = encode_tool_turn_record("", pending);
            messages.push(make_chat_message(Role::Assistant, encoded)?);
            pending.clear();
        }
        Ok(())
    };

    match req.input {
        Some(Value::String(s)) => {
            if !s.trim().is_empty() {
                messages.push(make_chat_message(Role::User, s)?);
            }
        }
        Some(Value::Array(items)) => {
            for item in items {
                let kind = item.get("type").and_then(Value::as_str).unwrap_or(
                    if item_role(&item).is_some() {
                        "message"
                    } else {
                        ""
                    },
                );
                match kind {
                    "function_call" => {
                        let call_id = item
                            .get("call_id")
                            .or_else(|| item.get("id"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let args = match item.get("arguments") {
                            Some(Value::String(s)) => s.clone(),
                            Some(other) => other.to_string(),
                            None => "{}".to_string(),
                        };
                        if call_id.is_empty() || name.is_empty() {
                            return Err(ServerError::Validation(
                                "function_call requires call_id and name".to_string(),
                            ));
                        }
                        id_to_name.insert(call_id.clone(), name.clone());
                        pending_calls.push((call_id, name, args));
                    }
                    "function_call_output" => {
                        flush_calls(&mut messages, &mut pending_calls)?;
                        let call_id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let name = id_to_name.get(&call_id).cloned().ok_or_else(|| {
                            ServerError::Validation(format!(
                                "unknown function_call_output call_id '{call_id}'"
                            ))
                        })?;
                        let out = match item.get("output") {
                            Some(Value::String(s)) => s.clone(),
                            Some(other) => other.to_string(),
                            None => String::new(),
                        };
                        let row = format!("[tool {name} {call_id}] {out}");
                        messages.push(make_chat_message(Role::System, row)?);
                    }
                    "message" => {
                        flush_calls(&mut messages, &mut pending_calls)?;
                        let role = match item_role(&item).unwrap_or("user") {
                            "system" | "developer" => Role::System,
                            "assistant" => Role::Assistant,
                            _ => Role::User,
                        };
                        let text = item.get("content").map(content_text).unwrap_or_default();
                        if !text.trim().is_empty() {
                            messages.push(make_chat_message(role, text)?);
                        }
                    }
                    _ => {
                        flush_calls(&mut messages, &mut pending_calls)?;
                    }
                }
            }
            flush_calls(&mut messages, &mut pending_calls)?;
        }
        _ => {
            return Err(ServerError::Validation(
                "input must be a string or an array of items".to_string(),
            ));
        }
    }
    if messages.is_empty() {
        return Err(ServerError::Validation(
            "request contains no non-empty messages".to_string(),
        ));
    }
    let mut tools = Vec::new();
    for t in req.tools.unwrap_or_default() {
        let f = t.get("function").unwrap_or(&t);
        let Some(name) = f.get("name").and_then(Value::as_str) else {
            continue;
        };
        tools.push(ToolSpec {
            name: name.to_string(),
            description: f
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            parameters_json: f
                .get("parameters")
                .map(Value::to_string)
                .unwrap_or_else(|| "{\"type\":\"object\"}".to_string()),
        });
    }
    Ok(ParsedChatRequest {
        messages,
        tools,
        stream: req.stream.unwrap_or(false),
    })
}

#[derive(Serialize, Clone)]
pub(super) struct OutputTextPart {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) text: String,
}

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum OutputItem {
    Message {
        id: String,
        role: &'static str,
        status: &'static str,
        content: Vec<OutputTextPart>,
    },
    FunctionCall {
        id: String,
        call_id: String,
        name: String,
        arguments: String,
        status: &'static str,
    },
}

#[derive(Serialize, Clone)]
pub(super) struct ResponsesUsage {
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) total_tokens: u64,
}

#[derive(Serialize, Clone)]
pub(super) struct ResponsesPayload {
    pub(super) id: String,
    pub(super) object: &'static str,
    pub(super) created_at: u64,
    pub(super) status: &'static str,
    pub(super) model: String,
    pub(super) output: Vec<OutputItem>,
    pub(super) usage: ResponsesUsage,
}

pub(super) fn make_message_item(id: &str, text: &str, status: &'static str) -> OutputItem {
    OutputItem::Message {
        id: id.to_string(),
        role: "assistant",
        status,
        content: vec![OutputTextPart {
            kind: "output_text",
            text: text.to_string(),
        }],
    }
}

pub(super) fn make_call_item(seq_id: &str, cid: &str, name: &str, args: &str) -> OutputItem {
    OutputItem::FunctionCall {
        id: seq_id.to_string(),
        call_id: cid.to_string(),
        name: name.to_string(),
        arguments: args.to_string(),
        status: "completed",
    }
}

pub fn build_responses_object(
    id: &str,
    created_at: u64,
    model: &str,
    reply: &CollectedReply,
) -> Vec<u8> {
    let mut output = Vec::new();
    if !reply.text.is_empty() {
        output.push(make_message_item(
            &format!("{id}-msg"),
            &reply.text,
            "completed",
        ));
    }
    for (i, (cid, name, args)) in reply.calls.iter().enumerate() {
        output.push(make_call_item(&format!("{id}-fc-{i}"), cid, name, args));
    }
    let payload = ResponsesPayload {
        id: id.to_string(),
        object: "response",
        created_at,
        status: "completed",
        model: model.to_string(),
        output,
        usage: ResponsesUsage {
            input_tokens: reply.prompt_tokens,
            output_tokens: reply.completion_tokens,
            total_tokens: reply.prompt_tokens.saturating_add(reply.completion_tokens),
        },
    };
    serde_json::to_vec(&payload).unwrap_or_default()
}

pub use super::responses_sse::ResponsesSseState;

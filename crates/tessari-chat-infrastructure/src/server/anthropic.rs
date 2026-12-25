//! Anthropic Messages and count_tokens conversion.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::ToolSpec;

use crate::engines::encode_tool_turn_record;

use super::chat_bridge::{content_text, make_chat_message, CollectedReply};

pub use super::anthropic_sse::AnthropicSseState;
use super::error::{ServerError, ServerResult};

pub struct ParsedAnthropicRequest {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSpec>,
    pub stream: bool,
    pub max_tokens: u64,
}

#[derive(Deserialize)]
struct AnthropicTool {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    input_schema: Option<Value>,
}

#[derive(Deserialize)]
struct AnthropicMessage {
    role: String,
    #[serde(default)]
    content: Option<Value>,
}

#[derive(Deserialize)]
struct AnthropicBody {
    #[serde(default)]
    system: Option<Value>,
    #[serde(default)]
    messages: Option<Vec<AnthropicMessage>>,
    #[serde(default)]
    max_tokens: Option<Value>,
    #[serde(default)]
    stream: Option<bool>,
    #[serde(default)]
    tools: Option<Vec<AnthropicTool>>,
}

fn system_text(system: Option<Value>) -> String {
    match system {
        Some(Value::String(s)) => s,
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

fn tool_result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(_)) => content.map(content_text).unwrap_or_default(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn parse_anthropic_parts(
    body: &[u8],
) -> ServerResult<(Vec<ChatMessage>, Vec<ToolSpec>, bool, u64)> {
    let req: AnthropicBody =
        serde_json::from_slice(body).map_err(|e| ServerError::Validation(e.to_string()))?;
    let max_tokens = req
        .max_tokens
        .as_ref()
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            ServerError::Validation("max_tokens is required and must be a positive integer".into())
        })?;
    let raw_messages = req
        .messages
        .filter(|m| !m.is_empty())
        .ok_or_else(|| ServerError::Validation("messages must be a non-empty array".to_string()))?;
    let mut messages = Vec::new();
    let sys = system_text(req.system);
    if !sys.trim().is_empty() {
        messages.push(make_chat_message(Role::System, sys)?);
    }
    let mut id_to_name: HashMap<String, String> = HashMap::new();
    for m in raw_messages {
        let Some(blocks) = &m.content else {
            return Err(ServerError::Validation(
                "each message requires content".to_string(),
            ));
        };
        if let Some(s) = blocks.as_str() {
            if !s.trim().is_empty() {
                let role = match m.role.as_str() {
                    "assistant" => Role::Assistant,
                    _ => Role::User,
                };
                messages.push(make_chat_message(role, s.to_string())?);
            }
            continue;
        }
        let arr = blocks.as_array().ok_or_else(|| {
            ServerError::Validation("message content must be a string or array".to_string())
        })?;
        let mut texts: Vec<&str> = Vec::new();
        let mut thinks: Vec<&str> = Vec::new();
        let mut calls: Vec<(String, String, String)> = Vec::new();
        let mut tool_rows: Vec<(String, String)> = Vec::new();
        for b in arr {
            match b.get("type").and_then(Value::as_str).unwrap_or("") {
                "text" => {
                    if let Some(t) = b.get("text").and_then(Value::as_str) {
                        if !t.trim().is_empty() {
                            texts.push(t);
                        }
                    }
                }
                "thinking" => {
                    if let Some(t) = b.get("thinking").and_then(Value::as_str) {
                        thinks.push(t);
                    }
                }
                "tool_use" => {
                    let id = b
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = b
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let input = b
                        .get("input")
                        .map(Value::to_string)
                        .unwrap_or_else(|| "{}".into());
                    if id.is_empty() || name.is_empty() {
                        return Err(ServerError::Validation(
                            "tool_use requires id and name".to_string(),
                        ));
                    }
                    id_to_name.insert(id.clone(), name.clone());
                    calls.push((id, name, input));
                }
                "tool_result" => {
                    let tid = b.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
                    let name = id_to_name.get(tid).cloned().ok_or_else(|| {
                        ServerError::Validation(format!("unknown tool_use_id '{tid}'"))
                    })?;
                    let out = tool_result_text(b.get("content"));
                    let row = format!("[tool {name} {tid}] {out}");
                    tool_rows.push((name, row));
                }
                _ => {}
            }
        }
        // Emit assistant turn before its tool results so wire_history binds rows positionally.
        if m.role.as_str() == "assistant" {
            let pre = texts.join("");
            let think = thinks.join("\n");
            if !calls.is_empty() {
                let mut msg =
                    make_chat_message(Role::Assistant, encode_tool_turn_record(&pre, &calls))?;
                if !think.trim().is_empty() {
                    msg = msg.with_reasoning(think);
                }
                messages.push(msg);
            } else if !pre.is_empty() {
                let mut msg = make_chat_message(Role::Assistant, pre)?;
                if !think.trim().is_empty() {
                    msg = msg.with_reasoning(think);
                }
                messages.push(msg);
            }
        } else {
            for (_, row) in &tool_rows {
                messages.push(make_chat_message(Role::System, row.clone())?);
            }
            let pre = texts.join("");
            if !pre.trim().is_empty() {
                messages.push(make_chat_message(Role::User, pre)?);
            }
        }
        if m.role.as_str() == "assistant" {
            for (_, row) in &tool_rows {
                messages.push(make_chat_message(Role::System, row.clone())?);
            }
        }
    }
    if messages.is_empty() {
        return Err(ServerError::Validation(
            "request contains no non-empty messages".to_string(),
        ));
    }
    let tools = req
        .tools
        .unwrap_or_default()
        .into_iter()
        .map(|t| ToolSpec {
            name: t.name,
            description: t.description.unwrap_or_default(),
            parameters_json: t
                .input_schema
                .map(|v| v.to_string())
                .unwrap_or_else(|| "{\"type\":\"object\"}".to_string()),
        })
        .collect();
    Ok((messages, tools, req.stream.unwrap_or(false), max_tokens))
}

pub fn parse_anthropic_messages(body: &[u8]) -> ServerResult<ParsedAnthropicRequest> {
    let (messages, tools, stream, max_tokens) = parse_anthropic_parts(body)?;
    Ok(ParsedAnthropicRequest {
        messages,
        tools,
        stream,
        max_tokens,
    })
}

#[derive(Serialize)]
struct CountTokensResponse {
    input_tokens: u64,
}

pub fn parse_anthropic_count_tokens(body: &[u8]) -> ServerResult<Vec<u8>> {
    #[derive(Deserialize)]
    struct CountBody {
        #[serde(default)]
        system: Option<Value>,
        #[serde(default)]
        messages: Option<Vec<AnthropicMessage>>,
    }
    let req: CountBody =
        serde_json::from_slice(body).map_err(|e| ServerError::Validation(e.to_string()))?;
    let mut bytes = u64::try_from(system_text(req.system).len()).unwrap_or(u64::MAX);
    let mut found = false;
    for m in req.messages.unwrap_or_default() {
        if let Some(c) = m.content {
            bytes = bytes.saturating_add(match &c {
                Value::String(s) => u64::try_from(s.len()).unwrap_or(u64::MAX),
                Value::Array(parts) => {
                    let mut sum = 0u64;
                    for p in parts {
                        if let Some(t) = p.get("text").and_then(Value::as_str) {
                            sum = sum.saturating_add(u64::try_from(t.len()).unwrap_or(u64::MAX));
                        }
                    }
                    sum
                }
                _ => 0,
            });
            found = true;
        }
    }
    let input_tokens = if bytes == 0 && !found {
        0
    } else {
        bytes.div_ceil(4)
    };
    serde_json::to_vec(&CountTokensResponse { input_tokens })
        .map_err(|e| ServerError::Upstream(e.to_string()))
}

pub(super) fn anthropic_stop(reason: &str, has_calls: bool) -> &'static str {
    match reason {
        "length" | "max_tokens" => "max_tokens",
        "tool_calls" | "tool_use" => "tool_use",
        _ if has_calls => "tool_use",
        _ => "end_turn",
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AnthropicOutBlock<'a> {
    Text {
        text: &'a str,
    },
    ToolUse {
        id: &'a str,
        name: &'a str,
        input: Value,
    },
}

#[derive(Serialize)]
pub(super) struct AnthropicUsage {
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
}

#[derive(Serialize)]
struct AnthropicMessageOut<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    role: &'static str,
    model: &'a str,
    content: Vec<AnthropicOutBlock<'a>>,
    stop_reason: &'static str,
    usage: AnthropicUsage,
}

pub fn build_anthropic_message(id: &str, model: &str, reply: &CollectedReply) -> Vec<u8> {
    let mut content = Vec::new();
    if !reply.text.is_empty() {
        content.push(AnthropicOutBlock::Text { text: &reply.text });
    }
    for (cid, name, args) in &reply.calls {
        let input = serde_json::from_str::<Value>(args)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
        content.push(AnthropicOutBlock::ToolUse {
            id: cid,
            name,
            input,
        });
    }
    if content.is_empty() {
        content.push(AnthropicOutBlock::Text { text: "" });
    }
    let body = AnthropicMessageOut {
        id,
        kind: "message",
        role: "assistant",
        model,
        content,
        stop_reason: anthropic_stop(&reply.finish_reason, !reply.calls.is_empty()),
        usage: AnthropicUsage {
            input_tokens: reply.prompt_tokens,
            output_tokens: reply.completion_tokens,
        },
    };
    serde_json::to_vec(&body).unwrap_or_default()
}

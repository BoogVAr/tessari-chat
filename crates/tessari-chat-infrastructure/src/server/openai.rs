//! OpenAI Chat Completions request/response/SSE conversion.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{EngineEvent, ToolSpec};

use crate::engines::encode_tool_turn_record;

use super::chat_bridge::{content_text, make_chat_message, CollectedReply};
use super::error::{ServerError, ServerResult};

pub struct ParsedChatRequest {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSpec>,
    pub stream: bool,
}

#[derive(Deserialize)]
struct OpenAiToolFn {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    parameters: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct OpenAiTool {
    #[serde(default)]
    #[serde(rename = "type")]
    kind: Option<String>,
    function: Option<OpenAiToolFn>,
}

#[derive(Deserialize)]
struct OpenAiCallFunction {
    name: String,
    #[serde(default)]
    arguments: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct OpenAiFnCall {
    #[serde(default)]
    id: Option<String>,
    function: OpenAiCallFunction,
}

#[derive(Deserialize)]
struct OpenAiMessage {
    role: String,
    #[serde(default)]
    content: Option<serde_json::Value>,
    #[serde(default)]
    tool_calls: Option<Vec<OpenAiFnCall>>,
    #[serde(default)]
    tool_call_id: Option<String>,
}

#[derive(Deserialize)]
struct OpenAiChatBody {
    #[serde(default)]
    messages: Option<Vec<OpenAiMessage>>,
    #[serde(default)]
    stream: Option<bool>,
    #[serde(default)]
    tools: Option<Vec<OpenAiTool>>,
}

fn arguments_text(value: Option<serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(s)) => s,
        Some(other) => other.to_string(),
        None => "{}".to_string(),
    }
}

fn parse_openai_tools(tools: Vec<OpenAiTool>) -> ServerResult<Vec<ToolSpec>> {
    let mut out = Vec::with_capacity(tools.len());
    for t in tools {
        if t.kind.as_deref().unwrap_or("function") != "function" {
            continue;
        }
        let f = t
            .function
            .ok_or_else(|| ServerError::Validation("tool entry missing function".to_string()))?;
        let schema = f
            .parameters
            .map(|v| v.to_string())
            .unwrap_or_else(|| "{\"type\":\"object\"}".to_string());
        out.push(ToolSpec {
            name: f.name,
            description: f.description.unwrap_or_default(),
            parameters_json: schema,
        });
    }
    Ok(out)
}

pub fn parse_openai_chat(body: &[u8]) -> ServerResult<ParsedChatRequest> {
    let req: OpenAiChatBody =
        serde_json::from_slice(body).map_err(|e| ServerError::Validation(e.to_string()))?;
    let raw_messages = req
        .messages
        .filter(|m| !m.is_empty())
        .ok_or_else(|| ServerError::Validation("messages must be a non-empty array".to_string()))?;
    let mut messages = Vec::new();
    let mut id_to_name: HashMap<String, String> = HashMap::new();
    for m in raw_messages {
        match m.role.as_str() {
            "system" | "developer" => {
                let text = m.content.as_ref().map(content_text).unwrap_or_default();
                if !text.trim().is_empty() {
                    messages.push(make_chat_message(Role::System, text)?);
                }
            }
            "user" => {
                let text = m.content.as_ref().map(content_text).unwrap_or_default();
                if !text.trim().is_empty() {
                    messages.push(make_chat_message(Role::User, text)?);
                }
            }
            "assistant" => {
                let text = m.content.as_ref().map(content_text).unwrap_or_default();
                let calls: Vec<(String, String, String)> = m
                    .tool_calls
                    .unwrap_or_default()
                    .into_iter()
                    .map(|tc| {
                        let id = tc.id.unwrap_or_default();
                        let args = arguments_text(tc.function.arguments);
                        (id, tc.function.name, args)
                    })
                    .collect();
                for (id, name, _) in &calls {
                    if !id.is_empty() {
                        id_to_name.insert(id.clone(), name.clone());
                    }
                }
                if !calls.is_empty() {
                    messages.push(make_chat_message(
                        Role::Assistant,
                        encode_tool_turn_record(&text, &calls),
                    )?);
                } else if !text.trim().is_empty() {
                    messages.push(make_chat_message(Role::Assistant, text)?);
                }
            }
            "tool" => {
                let call_id = m.tool_call_id.unwrap_or_default();
                let name = id_to_name.get(&call_id).cloned().ok_or_else(|| {
                    ServerError::Validation(format!("unknown tool_call_id '{call_id}'"))
                })?;
                let text = m.content.as_ref().map(content_text).unwrap_or_default();
                let row = format!("[tool {name} {call_id}] {text}");
                messages.push(make_chat_message(Role::System, row)?);
            }
            other => {
                return Err(ServerError::Validation(format!(
                    "unsupported role '{other}'"
                )));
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
        .map(parse_openai_tools)
        .transpose()?
        .unwrap_or_default();
    Ok(ParsedChatRequest {
        messages,
        tools,
        stream: req.stream.unwrap_or(false),
    })
}

pub(super) fn map_openai_finish(reason: &str, has_calls: bool) -> String {
    match reason {
        "length" | "max_tokens" => "length".to_string(),
        "tool_calls" => "tool_calls".to_string(),
        _ if has_calls => "tool_calls".to_string(),
        _ => "stop".to_string(),
    }
}

#[derive(Serialize)]
struct OutFunction {
    name: String,
    arguments: String,
}

#[derive(Serialize)]
struct OutToolCall {
    id: String,
    #[serde(rename = "type")]
    kind: &'static str,
    function: OutFunction,
}

#[derive(Serialize)]
struct CompletionMessage<'a> {
    role: &'static str,
    content: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<OutToolCall>>,
}

#[derive(Serialize)]
struct OutChoice<'a> {
    index: u32,
    message: CompletionMessage<'a>,
    finish_reason: String,
}

#[derive(Serialize)]
struct CompletionUsage {
    prompt_tokens: u64,
    completion_tokens: u64,
    total_tokens: u64,
}

#[derive(Serialize)]
struct CompletionBody<'a> {
    id: &'a str,
    object: &'static str,
    created: u64,
    model: &'a str,
    choices: Vec<OutChoice<'a>>,
    usage: CompletionUsage,
}

pub fn build_openai_completion(
    id: &str,
    created: u64,
    model: &str,
    reply: &CollectedReply,
) -> Vec<u8> {
    let has_calls = !reply.calls.is_empty();
    let tool_calls = if has_calls {
        Some(
            reply
                .calls
                .iter()
                .map(|(cid, name, args)| OutToolCall {
                    id: cid.clone(),
                    kind: "function",
                    function: OutFunction {
                        name: name.clone(),
                        arguments: args.clone(),
                    },
                })
                .collect(),
        )
    } else {
        None
    };
    let body = CompletionBody {
        id,
        object: "chat.completion",
        created,
        model,
        choices: vec![OutChoice {
            index: 0,
            message: CompletionMessage {
                role: "assistant",
                content: if reply.text.is_empty() {
                    None
                } else {
                    Some(&reply.text)
                },
                tool_calls,
            },
            finish_reason: map_openai_finish(&reply.finish_reason, has_calls),
        }],
        usage: CompletionUsage {
            prompt_tokens: reply.prompt_tokens,
            completion_tokens: reply.completion_tokens,
            total_tokens: reply.prompt_tokens.saturating_add(reply.completion_tokens),
        },
    };
    serde_json::to_vec(&body).unwrap_or_default()
}

fn data_frame<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value)
        .map(|json| format!("data: {json}\n\n"))
        .unwrap_or_default()
}

#[derive(Serialize)]
struct ChunkToolFunction<'a> {
    name: &'a str,
    arguments: &'a str,
}

#[derive(Serialize)]
struct ChunkToolCall<'a> {
    index: u32,
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    function: ChunkToolFunction<'a>,
}

#[derive(Serialize)]
struct ChunkDelta<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<ChunkToolCall<'a>>>,
}

#[derive(Serialize)]
struct ChunkChoice<'a> {
    index: u32,
    delta: ChunkDelta<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finish_reason: Option<String>,
}

#[derive(Serialize)]
struct DeltaChunk<'a> {
    id: &'a str,
    object: &'static str,
    created: u64,
    model: &'a str,
    choices: Vec<ChunkChoice<'a>>,
}

#[derive(Serialize)]
struct UsageChunk<'a> {
    id: &'a str,
    object: &'static str,
    created: u64,
    model: &'a str,
    choices: Vec<u8>,
    usage: CompletionUsage,
}

pub struct OpenAiSseState {
    id: String,
    created: u64,
    model: String,
    role_sent: bool,
    saw_tool: bool,
    tool_index: u32,
    prompt_tokens: u64,
    completion_tokens: u64,
    finish_reason: Option<String>,
    finished: bool,
}

impl OpenAiSseState {
    pub fn new(id: &str, created: u64, model: &str) -> Self {
        Self {
            id: id.to_string(),
            created,
            model: model.to_string(),
            role_sent: false,
            saw_tool: false,
            tool_index: 0,
            prompt_tokens: 0,
            completion_tokens: 0,
            finish_reason: None,
            finished: false,
        }
    }

    fn delta_frame(&self, delta: ChunkDelta<'_>, finish_reason: Option<String>) -> String {
        data_frame(&DeltaChunk {
            id: &self.id,
            object: "chat.completion.chunk",
            created: self.created,
            model: &self.model,
            choices: vec![ChunkChoice {
                index: 0,
                delta,
                finish_reason,
            }],
        })
    }

    pub fn on_event(&mut self, ev: &EngineEvent) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        match ev {
            EngineEvent::Token { delta } if !delta.is_empty() => {
                let role = if self.role_sent {
                    None
                } else {
                    Some("assistant")
                };
                self.role_sent = true;
                vec![self.delta_frame(
                    ChunkDelta {
                        role,
                        content: Some(delta.as_str()),
                        tool_calls: None,
                    },
                    None,
                )]
            }
            EngineEvent::ToolCall {
                id,
                name,
                arguments,
            } => {
                self.saw_tool = true;
                let idx = self.tool_index;
                self.tool_index = self.tool_index.saturating_add(1);
                let role = if self.role_sent {
                    None
                } else {
                    Some("assistant")
                };
                self.role_sent = true;
                vec![self.delta_frame(
                    ChunkDelta {
                        role,
                        content: None,
                        tool_calls: Some(vec![ChunkToolCall {
                            index: idx,
                            id,
                            kind: "function",
                            function: ChunkToolFunction { name, arguments },
                        }]),
                    },
                    None,
                )]
            }
            EngineEvent::Usage {
                prompt_tokens,
                completion_tokens,
                ..
            } => {
                self.prompt_tokens = *prompt_tokens;
                self.completion_tokens = *completion_tokens;
                Vec::new()
            }
            EngineEvent::FinishReason { reason } => {
                self.finish_reason = Some(reason.clone());
                Vec::new()
            }
            EngineEvent::UnreadToolCall => {
                self.finish_reason = Some("stop".to_string());
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    pub fn finish(&mut self) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let reason = map_openai_finish(
            self.finish_reason.as_deref().unwrap_or("stop"),
            self.saw_tool,
        );
        let mut out = vec![self.delta_frame(
            ChunkDelta {
                role: None,
                content: None,
                tool_calls: None,
            },
            Some(reason),
        )];
        out.push(data_frame(&UsageChunk {
            id: &self.id,
            object: "chat.completion.chunk",
            created: self.created,
            model: &self.model,
            choices: Vec::new(),
            usage: CompletionUsage {
                prompt_tokens: self.prompt_tokens,
                completion_tokens: self.completion_tokens,
                total_tokens: self.prompt_tokens.saturating_add(self.completion_tokens),
            },
        }));
        out.push("data: [DONE]\n\n".to_string());
        out
    }
}

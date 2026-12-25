//! Anthropic Messages request body serialization from OpenAI-shaped `WireMessage` history.

use serde::Serialize;
use serde_json::{Map, Value};
use tessari_chat_core::engines::ChatRequest;
use tessari_chat_core::Error as CoreError;

use super::cloud_anthropic::ANTHROPIC_DEFAULT_MAX_TOKENS;
use super::openai::fold_system_messages;
use super::wire_history::WireMessage;

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum AnthBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        // Dynamic tool arguments JSON object map (runtime argument schema).
        input: Map<String, Value>,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
    },
}

pub(super) struct AnthMessage {
    pub role: &'static str,
    pub content: Vec<AnthBlock>,
}

impl Serialize for AnthMessage {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct View<'a> {
            role: &'a str,
            content: &'a [AnthBlock],
        }
        View {
            role: self.role,
            content: &self.content,
        }
        .serialize(s)
    }
}

#[derive(Serialize)]
pub(super) struct AnthTool<'a> {
    name: &'a str,
    description: &'a str,
    // Dynamic tool input_schema JSON object map (runtime JSON schema from ToolSpec).
    input_schema: Map<String, Value>,
}

#[derive(Serialize)]
pub(super) struct AnthChatBody<'a> {
    model: &'a str,
    max_tokens: u32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    messages: Vec<AnthMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<AnthTool<'a>>,
}

fn wire_text(w: &WireMessage) -> String {
    if let Some(c) = &w.content {
        return c.clone();
    }
    match &w.content_parts {
        Some(parts) => parts
            .iter()
            .filter_map(|p| match p {
                super::wire_history::WireContentPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    }
}

fn parse_object_map(raw: &str) -> Map<String, Value> {
    serde_json::from_str::<Map<String, Value>>(raw).unwrap_or_default()
}

pub(super) fn build_body_bytes(
    request: &ChatRequest,
    model_id: &str,
    context_window: Option<u64>,
) -> Result<Vec<u8>, CoreError> {
    let wires = fold_system_messages(&request.messages);
    let mut systems: Vec<String> = Vec::new();
    let mut converted: Vec<AnthMessage> = Vec::new();

    for w in &wires {
        if w.role == "system" {
            let t = wire_text(w);
            if !t.trim().is_empty() {
                systems.push(t);
            }
            continue;
        }
        if w.role == "assistant" {
            let mut blocks: Vec<AnthBlock> = Vec::new();
            let t = wire_text(w);
            if !t.trim().is_empty() {
                blocks.push(AnthBlock::Text { text: t });
            }
            if let Some(calls) = &w.tool_calls {
                for tc in calls {
                    blocks.push(AnthBlock::ToolUse {
                        id: tc.id.clone(),
                        name: tc.function.name.clone(),
                        input: parse_object_map(&tc.function.arguments),
                    });
                }
            }
            if !blocks.is_empty() {
                converted.push(AnthMessage {
                    role: "assistant",
                    content: blocks,
                });
            }
        } else if w.role == "user" {
            let t = wire_text(w);
            if !t.trim().is_empty() {
                converted.push(AnthMessage {
                    role: "user",
                    content: vec![AnthBlock::Text { text: t }],
                });
            }
        } else if w.role == "tool" {
            let block = AnthBlock::ToolResult {
                tool_use_id: w.tool_call_id.clone().unwrap_or_default(),
                content: w.content.clone().unwrap_or_default(),
            };
            if let Some(last) = converted.last_mut().filter(|m| m.role == "user") {
                last.content.push(block);
            } else {
                converted.push(AnthMessage {
                    role: "user",
                    content: vec![block],
                });
            }
        }
    }

    let mut merged: Vec<AnthMessage> = Vec::with_capacity(converted.len());
    for m in converted {
        if let Some(last) = merged.last_mut().filter(|l| l.role == m.role) {
            last.content.extend(m.content);
        } else {
            merged.push(m);
        }
    }

    if merged.is_empty() {
        return Err(CoreError::Validation(
            "anthropic request has no convertible messages",
        ));
    }
    if merged.first().map(|m| m.role) != Some("user") {
        return Err(CoreError::Validation(
            "anthropic messages must start with user role",
        ));
    }

    let ctx_u32 = context_window.map(|w| u32::try_from(w).unwrap_or(u32::MAX));
    let max_tokens = ctx_u32
        .map(|c| c.min(ANTHROPIC_DEFAULT_MAX_TOKENS))
        .unwrap_or(ANTHROPIC_DEFAULT_MAX_TOKENS)
        .max(1);
    let system = if systems.is_empty() {
        None
    } else {
        Some(systems.join("\n\n"))
    };
    let tools: Vec<AnthTool<'_>> = request
        .tools
        .iter()
        .map(|t| AnthTool {
            name: &t.name,
            description: &t.description,
            input_schema: parse_object_map(&t.parameters_json),
        })
        .collect();

    let body = AnthChatBody {
        model: model_id,
        max_tokens,
        stream: true,
        system,
        messages: merged,
        tools,
    };
    serde_json::to_vec(&body).map_err(|e| {
        CoreError::Engine(super::cloud_http::redacted_excerpt(&e.to_string(), "", 300))
    })
}

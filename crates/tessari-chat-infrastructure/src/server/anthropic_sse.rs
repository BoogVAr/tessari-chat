use serde::Serialize;

use tessari_chat_core::engines::EngineEvent;

use super::anthropic::{anthropic_stop, AnthropicUsage};

fn sse_frame<T: Serialize>(kind: &str, value: &T) -> String {
    serde_json::to_string(value)
        .map(|json| format!("event: {kind}\ndata: {json}\n\n"))
        .unwrap_or_default()
}

#[derive(Serialize)]
struct StartMessage<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    role: &'static str,
    model: &'a str,
    content: Vec<u8>,
    usage: AnthropicUsage,
}

#[derive(Serialize)]
struct MessageStart<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    message: StartMessage<'a>,
}

#[derive(Serialize)]
struct BlockStartText {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'static str,
}

#[derive(Serialize)]
struct EmptyInput {}

#[derive(Serialize)]
struct BlockStartTool<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    id: &'a str,
    name: &'a str,
    input: EmptyInput,
}

#[derive(Serialize)]
struct BlockStart<B: Serialize> {
    #[serde(rename = "type")]
    kind: &'static str,
    index: u64,
    content_block: B,
}

#[derive(Serialize)]
struct TextDelta<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct InputJsonDelta<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    partial_json: &'a str,
}

#[derive(Serialize)]
struct BlockDelta<D: Serialize> {
    #[serde(rename = "type")]
    kind: &'static str,
    index: u64,
    delta: D,
}

#[derive(Serialize)]
struct BlockStop {
    #[serde(rename = "type")]
    kind: &'static str,
    index: u64,
}

#[derive(Serialize)]
struct MessageDeltaBody {
    stop_reason: &'static str,
    stop_sequence: Option<String>,
}

#[derive(Serialize)]
struct MessageDeltaUsage {
    output_tokens: u64,
}

#[derive(Serialize)]
struct MessageDelta {
    #[serde(rename = "type")]
    kind: &'static str,
    delta: MessageDeltaBody,
    usage: MessageDeltaUsage,
}

#[derive(Serialize)]
struct MessageStop {
    #[serde(rename = "type")]
    kind: &'static str,
}

pub struct AnthropicSseState {
    id: String,
    model: String,
    started: bool,
    finished: bool,
    open_text: Option<u64>,
    next_index: u64,
    prompt_tokens: u64,
    output_tokens: u64,
    finish_reason: Option<String>,
    saw_tool: bool,
}

impl AnthropicSseState {
    pub fn new(id: &str, model: &str) -> Self {
        Self {
            id: id.to_string(),
            model: model.to_string(),
            started: false,
            finished: false,
            open_text: None,
            next_index: 0,
            prompt_tokens: 0,
            output_tokens: 0,
            finish_reason: None,
            saw_tool: false,
        }
    }

    pub fn start(&mut self) -> Vec<String> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        vec![sse_frame(
            "message_start",
            &MessageStart {
                kind: "message_start",
                message: StartMessage {
                    id: &self.id,
                    kind: "message",
                    role: "assistant",
                    model: &self.model,
                    content: Vec::new(),
                    usage: AnthropicUsage {
                        input_tokens: self.prompt_tokens,
                        output_tokens: 0,
                    },
                },
            },
        )]
    }

    fn close_text(&mut self) -> Vec<String> {
        match self.open_text.take() {
            Some(idx) => vec![sse_frame(
                "content_block_stop",
                &BlockStop {
                    kind: "content_block_stop",
                    index: idx,
                },
            )],
            None => Vec::new(),
        }
    }

    pub fn on_event(&mut self, ev: &EngineEvent) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        let mut out = self.start();
        match ev {
            EngineEvent::Token { delta } if !delta.is_empty() => {
                if self.open_text.is_none() {
                    let idx = self.next_index;
                    self.next_index = self.next_index.saturating_add(1);
                    self.open_text = Some(idx);
                    out.push(sse_frame(
                        "content_block_start",
                        &BlockStart {
                            kind: "content_block_start",
                            index: idx,
                            content_block: BlockStartText {
                                kind: "text",
                                text: "",
                            },
                        },
                    ));
                }
                if let Some(idx) = self.open_text {
                    out.push(sse_frame(
                        "content_block_delta",
                        &BlockDelta {
                            kind: "content_block_delta",
                            index: idx,
                            delta: TextDelta {
                                kind: "text_delta",
                                text: delta,
                            },
                        },
                    ));
                }
            }
            EngineEvent::ToolCall {
                id,
                name,
                arguments,
            } => {
                out.extend(self.close_text());
                let idx = self.next_index;
                self.next_index = self.next_index.saturating_add(1);
                self.saw_tool = true;
                out.push(sse_frame(
                    "content_block_start",
                    &BlockStart {
                        kind: "content_block_start",
                        index: idx,
                        content_block: BlockStartTool {
                            kind: "tool_use",
                            id,
                            name,
                            input: EmptyInput {},
                        },
                    },
                ));
                out.push(sse_frame(
                    "content_block_delta",
                    &BlockDelta {
                        kind: "content_block_delta",
                        index: idx,
                        delta: InputJsonDelta {
                            kind: "input_json_delta",
                            partial_json: arguments,
                        },
                    },
                ));
                out.push(sse_frame(
                    "content_block_stop",
                    &BlockStop {
                        kind: "content_block_stop",
                        index: idx,
                    },
                ));
            }
            EngineEvent::Usage {
                prompt_tokens,
                completion_tokens,
                ..
            } => {
                self.prompt_tokens = *prompt_tokens;
                self.output_tokens = *completion_tokens;
            }
            EngineEvent::FinishReason { reason } => {
                self.finish_reason = Some(reason.clone());
            }
            _ => {}
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        let mut out = self.start();
        out.extend(self.close_text());
        self.finished = true;
        let reason_str = self.finish_reason.as_deref().unwrap_or("stop");
        let stop_reason = anthropic_stop(reason_str, self.saw_tool);
        out.push(sse_frame(
            "message_delta",
            &MessageDelta {
                kind: "message_delta",
                delta: MessageDeltaBody {
                    stop_reason,
                    stop_sequence: None,
                },
                usage: MessageDeltaUsage {
                    output_tokens: self.output_tokens,
                },
            },
        ));
        out.push(sse_frame(
            "message_stop",
            &MessageStop {
                kind: "message_stop",
            },
        ));
        out
    }
}

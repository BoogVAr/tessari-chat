use serde::Serialize;

use tessari_chat_core::engines::EngineEvent;

use super::responses::{
    make_call_item, make_message_item, now_secs, OutputItem, ResponsesPayload, ResponsesUsage,
};

fn sse_frame<T: Serialize>(kind: &str, value: &T) -> String {
    serde_json::to_string(value)
        .map(|json| format!("event: {kind}\ndata: {json}\n\n"))
        .unwrap_or_default()
}

#[derive(Serialize)]
struct ResponseEvent {
    #[serde(rename = "type")]
    kind: &'static str,
    sequence_number: u64,
    response: ResponsesPayload,
}

#[derive(Serialize)]
struct ItemEvent {
    #[serde(rename = "type")]
    kind: &'static str,
    sequence_number: u64,
    output_index: u64,
    item: OutputItem,
}

#[derive(Serialize)]
struct TextDeltaEvent<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    sequence_number: u64,
    item_id: &'a str,
    output_index: u64,
    content_index: u32,
    delta: &'a str,
}

#[derive(Serialize)]
struct ArgsDeltaEvent<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    sequence_number: u64,
    item_id: &'a str,
    output_index: u64,
    delta: &'a str,
}

#[derive(Serialize)]
struct ArgsDoneEvent<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    sequence_number: u64,
    item_id: &'a str,
    output_index: u64,
    arguments: &'a str,
}

pub struct ResponsesSseState {
    id: String,
    created_at: u64,
    model: String,
    seq: u64,
    started: bool,
    finished: bool,
    msg_open: bool,
    cur_text: String,
    cur_index: u64,
    next_index: u64,
    completed_items: Vec<OutputItem>,
    prompt_tokens: u64,
    completion_tokens: u64,
}

impl ResponsesSseState {
    pub fn new(id: &str, model: &str) -> Self {
        Self {
            id: id.to_string(),
            created_at: now_secs(),
            model: model.to_string(),
            seq: 0,
            started: false,
            finished: false,
            msg_open: false,
            cur_text: String::new(),
            cur_index: 0,
            next_index: 0,
            completed_items: Vec::new(),
            prompt_tokens: 0,
            completion_tokens: 0,
        }
    }

    fn next_seq(&mut self) -> u64 {
        let s = self.seq;
        self.seq = self.seq.saturating_add(1);
        s
    }

    fn msg_item_id(&self) -> String {
        format!("{}-msg-{}", self.id, self.cur_index)
    }

    pub fn start(&mut self) -> Vec<String> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        let seq = self.next_seq();
        let response = ResponsesPayload {
            id: self.id.clone(),
            object: "response",
            created_at: self.created_at,
            status: "in_progress",
            model: self.model.clone(),
            output: Vec::new(),
            usage: ResponsesUsage {
                input_tokens: 0,
                output_tokens: 0,
                total_tokens: 0,
            },
        };
        vec![sse_frame(
            "response.created",
            &ResponseEvent {
                kind: "response.created",
                sequence_number: seq,
                response,
            },
        )]
    }

    fn open_message(&mut self) -> Vec<String> {
        if self.msg_open {
            return Vec::new();
        }
        self.msg_open = true;
        self.cur_text.clear();
        self.cur_index = self.next_index;
        self.next_index = self.next_index.saturating_add(1);
        let seq = self.next_seq();
        let item_id = self.msg_item_id();
        let item = make_message_item(&item_id, "", "in_progress");
        vec![sse_frame(
            "response.output_item.added",
            &ItemEvent {
                kind: "response.output_item.added",
                sequence_number: seq,
                output_index: self.cur_index,
                item,
            },
        )]
    }

    fn close_message(&mut self) -> Vec<String> {
        if !self.msg_open {
            return Vec::new();
        }
        self.msg_open = false;
        let item_id = self.msg_item_id();
        let item = make_message_item(&item_id, &self.cur_text, "completed");
        self.completed_items.push(item.clone());
        let seq = self.next_seq();
        vec![sse_frame(
            "response.output_item.done",
            &ItemEvent {
                kind: "response.output_item.done",
                sequence_number: seq,
                output_index: self.cur_index,
                item,
            },
        )]
    }

    pub fn on_event(&mut self, ev: &EngineEvent) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        let mut out = self.start();
        match ev {
            EngineEvent::Token { delta } if !delta.is_empty() => {
                out.extend(self.open_message());
                self.cur_text.push_str(delta);
                let seq = self.next_seq();
                out.push(sse_frame(
                    "response.output_text.delta",
                    &TextDeltaEvent {
                        kind: "response.output_text.delta",
                        sequence_number: seq,
                        item_id: &self.msg_item_id(),
                        output_index: self.cur_index,
                        content_index: 0,
                        delta,
                    },
                ));
            }
            EngineEvent::ToolCall {
                id,
                name,
                arguments,
            } => {
                out.extend(self.close_message());
                let idx = self.next_index;
                self.next_index = self.next_index.saturating_add(1);
                let item_id = format!("{}-fc-{idx}", self.id);
                let seq1 = self.next_seq();
                out.push(sse_frame(
                    "response.output_item.added",
                    &ItemEvent {
                        kind: "response.output_item.added",
                        sequence_number: seq1,
                        output_index: idx,
                        item: make_call_item(&item_id, id, name, ""),
                    },
                ));
                let seq2 = self.next_seq();
                out.push(sse_frame(
                    "response.function_call_arguments.delta",
                    &ArgsDeltaEvent {
                        kind: "response.function_call_arguments.delta",
                        sequence_number: seq2,
                        item_id: &item_id,
                        output_index: idx,
                        delta: arguments,
                    },
                ));
                let seq3 = self.next_seq();
                out.push(sse_frame(
                    "response.function_call_arguments.done",
                    &ArgsDoneEvent {
                        kind: "response.function_call_arguments.done",
                        sequence_number: seq3,
                        item_id: &item_id,
                        output_index: idx,
                        arguments,
                    },
                ));
                let item = make_call_item(&item_id, id, name, arguments);
                let seq4 = self.next_seq();
                out.push(sse_frame(
                    "response.output_item.done",
                    &ItemEvent {
                        kind: "response.output_item.done",
                        sequence_number: seq4,
                        output_index: idx,
                        item: item.clone(),
                    },
                ));
                self.completed_items.push(item);
            }
            EngineEvent::Usage {
                prompt_tokens,
                completion_tokens,
                ..
            } => {
                self.prompt_tokens = *prompt_tokens;
                self.completion_tokens = *completion_tokens;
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
        out.extend(self.close_message());
        self.finished = true;
        let response = ResponsesPayload {
            id: self.id.clone(),
            object: "response",
            created_at: self.created_at,
            status: "completed",
            model: self.model.clone(),
            output: self.completed_items.clone(),
            usage: ResponsesUsage {
                input_tokens: self.prompt_tokens,
                output_tokens: self.completion_tokens,
                total_tokens: self.prompt_tokens.saturating_add(self.completion_tokens),
            },
        };
        let seq = self.next_seq();
        out.push(sse_frame(
            "response.completed",
            &ResponseEvent {
                kind: "response.completed",
                sequence_number: seq,
                response,
            },
        ));
        out
    }
}

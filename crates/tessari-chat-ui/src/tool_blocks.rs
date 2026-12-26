//! Pure chronological turn-block model separating thinking, preamble text and tool groups.

use std::collections::HashMap;

use serde::Deserialize;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_types::MessageId;

#[cfg(test)]
mod tests;

pub(crate) mod live;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallStatus {
    Done,
    Failed,
    Pending,
}

impl CallStatus {
    pub fn marker(self) -> &'static str {
        match self {
            Self::Done => "\u{2713}",
            Self::Failed => "\u{2715}",
            Self::Pending => "\u{2026}",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Pending => "running...",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallItem {
    pub key: String,
    pub result_message_id: Option<MessageId>,
    pub call_id: Option<String>,
    pub name: String,
    pub verb: String,
    pub target: String,
    pub status: CallStatus,
    pub output: String,
    pub size_label: Option<String>,
    pub arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolGroup {
    pub anchor: MessageId,
    pub calls: Vec<ToolCallItem>,
    pub summary: String,
    pub failed_count: usize,
    pub default_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnBlock {
    Thinking { message_id: MessageId, text: String },
    Text { message_id: MessageId, text: String },
    ToolGroup(ToolGroup),
}

#[derive(Deserialize)]
struct RecordedCall {
    #[serde(default)]
    id: Option<String>,
    name: String,
    arguments: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredTurn {
    Legacy(Vec<RecordedCall>),
    WithContent {
        #[serde(default)]
        content: String,
        calls: Vec<RecordedCall>,
    },
}

pub fn parse_stored_tool_result(content: &str) -> Option<(String, String, String)> {
    let rest = content.strip_prefix("[tool ")?;
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let close = rest[..line_end].rfind("] ")?;
    let head = &rest[..close];
    let (name, target) = head.split_once(' ').unwrap_or((head, ""));
    if name.trim().is_empty() {
        return None;
    }
    Some((
        name.trim().to_string(),
        target.trim().to_string(),
        rest[close + 2..].to_string(),
    ))
}

pub fn is_tool_result_text(content: &str) -> bool {
    parse_stored_tool_result(content).is_some()
}

pub const HOOK_TOOL_NAME: &str = "plugin_hook";

pub fn format_hook_chat_row(target: &str, body: &str) -> String {
    format!("[tool {HOOK_TOOL_NAME} {target}] {body}")
}

pub fn hook_chat_row_body(event: &str, kind: &str, text: &str) -> String {
    let prefix = if kind == "blocked" {
        "blocked"
    } else {
        "fired"
    };
    format!("{prefix}: {text}\nEvent: {event}")
        .chars()
        .take(4_000)
        .collect()
}

pub fn hook_row_status_label(item: &ToolCallItem) -> &'static str {
    if item.name == HOOK_TOOL_NAME {
        if item.status == CallStatus::Failed {
            "blocked"
        } else {
            "fired"
        }
    } else {
        item.status.label()
    }
}

pub(crate) use labels::write_size_label;
pub use labels::{group_line_for_tools, row_verb, target_from_args};
mod labels;

pub(crate) fn status_of(name: &str, output: &str) -> CallStatus {
    if name == HOOK_TOOL_NAME {
        return if output.starts_with("blocked:") {
            CallStatus::Failed
        } else {
            CallStatus::Done
        };
    }
    if output.starts_with("error:") {
        return CallStatus::Failed;
    }
    if matches!(name, "bash" | "shell" | "run_command") {
        for line in output
            .lines()
            .filter(|l| !l.trim().is_empty())
            .rev()
            .take(5)
        {
            let t = line.trim();
            if let Some(inner) = t.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                let code = inner
                    .strip_prefix("exit code:")
                    .or_else(|| inner.strip_prefix("exit"))
                    .map(str::trim);
                if let Some(code) = code {
                    if !code.is_empty() && code.chars().all(|c| c.is_ascii_digit()) && code != "0" {
                        return CallStatus::Failed;
                    }
                }
            }
            if t.starts_with("[timed out after") || t.starts_with("[killed by signal:") {
                return CallStatus::Failed;
            }
        }
    }
    CallStatus::Done
}

fn call_from_result(
    anchor: MessageId,
    pos: usize,
    msg_id: MessageId,
    name: String,
    target: String,
    output: String,
) -> ToolCallItem {
    let status = status_of(&name, &output);
    ToolCallItem {
        key: format!("{anchor}:{pos}"),
        result_message_id: Some(msg_id),
        call_id: None,
        verb: row_verb(&name),
        name,
        target,
        status,
        output,
        size_label: None,
        arguments: String::new(),
    }
}

fn make_group(anchor: MessageId, calls: Vec<ToolCallItem>) -> ToolGroup {
    let failed_count = calls
        .iter()
        .filter(|c| c.status == CallStatus::Failed)
        .count();
    let names: Vec<&str> = calls.iter().map(|c| c.name.as_str()).collect();
    let mut summary = group_line_for_tools(&names, failed_count);
    if summary.is_empty() {
        summary = format!("Tools · {}", calls.len());
    }
    ToolGroup {
        anchor,
        calls,
        summary,
        failed_count,
        default_open: false,
    }
}

fn strip_display_tool_markup(text: &str) -> String {
    const OPEN: &str = "<tool_call>";
    const CLOSE: &str = "</tool_call>";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        out.push_str(&rest[..start]);
        match rest[start + OPEN.len()..].find(CLOSE) {
            Some(rel_end) => {
                let after = start + OPEN.len() + rel_end + CLOSE.len();
                rest = &rest[after..];
            }
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

pub fn build_turn_blocks(messages: &[ChatMessage]) -> Vec<TurnBlock> {
    let mut blocks = Vec::new();
    let mut index = 0;
    while index < messages.len() {
        let m = &messages[index];
        if m.role() == Role::Assistant {
            if let Some(reasoning) = m.reasoning().map(str::trim).filter(|r| !r.is_empty()) {
                blocks.push(TurnBlock::Thinking {
                    message_id: m.id(),
                    text: reasoning.to_string(),
                });
            }
            let stripped = m.content().strip_prefix('\u{2692}').map(str::trim);
            if let Some(after_hammer) = stripped {
                let decoded = serde_json::from_str::<StoredTurn>(after_hammer).ok();
                let mut contiguous: Vec<(MessageId, String, String, String)> = Vec::new();
                let mut next = index + 1;
                while next < messages.len() && messages[next].role() == Role::System {
                    let Some((n, t, o)) = parse_stored_tool_result(messages[next].content()) else {
                        break;
                    };
                    contiguous.push((messages[next].id(), n, t, o));
                    next += 1;
                }

                let mut group_anchor = m.id();
                let mut items: Vec<ToolCallItem> = Vec::new();
                match decoded {
                    Some(StoredTurn::Legacy(calls)) => {
                        group_anchor = m.id();
                        items.extend(build_call_items(m.id(), &calls, &contiguous));
                    }
                    Some(StoredTurn::WithContent { content, calls }) => {
                        let clean = strip_display_tool_markup(&content);
                        if !clean.is_empty() {
                            blocks.push(TurnBlock::Text {
                                message_id: m.id(),
                                text: clean,
                            });
                        }
                        items.extend(build_call_items(m.id(), &calls, &contiguous));
                    }
                    None => {
                        let clean = strip_display_tool_markup(after_hammer);
                        if !clean.is_empty() {
                            blocks.push(TurnBlock::Text {
                                message_id: m.id(),
                                text: clean,
                            });
                        }
                    }
                }
                // Any result rows not already represented (e.g. legacy non-JSON turn) ride in the group.
                let present: std::collections::HashSet<MessageId> =
                    items.iter().filter_map(|i| i.result_message_id).collect();
                let mut extra_pos = items.len();
                for (rid, name, target, output) in &contiguous {
                    if !present.contains(rid) {
                        items.push(call_from_result(
                            group_anchor,
                            extra_pos,
                            *rid,
                            name.clone(),
                            target.clone(),
                            output.clone(),
                        ));
                        extra_pos += 1;
                    }
                }
                if !items.is_empty() {
                    blocks.push(TurnBlock::ToolGroup(make_group(group_anchor, items)));
                }
                index = next;
                continue;
            }
        }
        if m.role() == Role::System && is_tool_result_text(m.content()) {
            let anchor = m.id();
            let mut items = Vec::new();
            while index < messages.len() && messages[index].role() == Role::System {
                let Some((name, target, output)) =
                    parse_stored_tool_result(messages[index].content())
                else {
                    break;
                };
                let pos = items.len();
                items.push(call_from_result(
                    anchor,
                    pos,
                    messages[index].id(),
                    name,
                    target,
                    output,
                ));
                index += 1;
            }
            blocks.push(TurnBlock::ToolGroup(make_group(anchor, items)));
            continue;
        }
        let text = if m.role() == Role::Assistant {
            strip_display_tool_markup(m.content())
        } else {
            m.content().to_string()
        };
        if !text.is_empty() {
            blocks.push(TurnBlock::Text {
                message_id: m.id(),
                text,
            });
        }
        index += 1;
    }

    let last_group = blocks
        .iter()
        .rposition(|b| matches!(b, TurnBlock::ToolGroup(_)));
    for (i, block) in blocks.iter_mut().enumerate() {
        if let TurnBlock::ToolGroup(group) = block {
            group.default_open = Some(i) == last_group;
        }
    }
    blocks
}

fn build_call_items(
    anchor: MessageId,
    calls: &[RecordedCall],
    results: &[(MessageId, String, String, String)],
) -> Vec<ToolCallItem> {
    let mut used = vec![false; results.len()];
    let mut out = Vec::with_capacity(calls.len());
    for (pos, call) in calls.iter().enumerate() {
        let matched = results
            .iter()
            .enumerate()
            .position(|(i, r)| !used[i] && r.1 == call.name);
        if let Some(mi) = matched {
            used[mi] = true;
        }
        let base = call_from_result(
            anchor,
            pos,
            anchor,
            call.name.clone(),
            target_from_args(&call.name, &call.arguments),
            String::new(),
        );
        let item = match matched {
            Some(mi) => {
                let (rid, _, header_target, output) = &results[mi];
                let target = if base.target.is_empty() {
                    header_target.clone()
                } else {
                    base.target
                };
                let status = status_of(&call.name, output);
                ToolCallItem {
                    key: format!("{anchor}:{pos}"),
                    result_message_id: Some(*rid),
                    call_id: call.id.clone(),
                    verb: row_verb(&call.name),
                    name: call.name.clone(),
                    target,
                    status,
                    output: output.clone(),
                    size_label: write_size_label(&call.name, &call.arguments),
                    arguments: call.arguments.clone(),
                }
            }
            None => ToolCallItem {
                call_id: call.id.clone(),
                status: CallStatus::Pending,
                ..base
            },
        };
        out.push(item);
    }
    out
}

pub fn is_group_open(
    overrides: &HashMap<MessageId, bool>,
    anchor: MessageId,
    default_open: bool,
) -> bool {
    overrides.get(&anchor).copied().unwrap_or(default_open)
}

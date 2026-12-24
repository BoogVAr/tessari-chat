use super::*;
use serde_json::json;
use tessari_chat_core::chats::Role;
use tessari_chat_types::ChatId;

fn msg(role: Role, content: String) -> ChatMessage {
    ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        role,
        content,
        std::time::SystemTime::now(),
    )
    .expect("valid message")
}

fn turn_line(preamble: &str, calls: serde_json::Value) -> String {
    format!("⚒ {}", json!({"content": preamble, "calls": calls}))
}

fn tool_result(name: &str, target: &str, output: &str) -> String {
    if target.is_empty() {
        format!("[tool {name}] {output}")
    } else {
        format!("[tool {name} {target}] {output}")
    }
}

#[test]
fn group_line_follows_strata_grammar_and_never_hides_failures() {
    assert_eq!(
        group_line_for_tools(&["bash", "bash", "read"], 0),
        "Ran 2 commands, read a file"
    );
    assert_eq!(
        group_line_for_tools(&["bash", "read"], 0),
        "Ran a command, read a file"
    );
    assert_eq!(
        group_line_for_tools(&["read", "read", "read"], 0),
        "Read 3 files"
    );
    assert_eq!(
        group_line_for_tools(&["edit", "glob", "grep"], 0),
        "Edited a file, searched 2 searches"
    );
    assert_eq!(
        group_line_for_tools(&["write", "write"], 0),
        "Wrote 2 files"
    );
    assert_eq!(group_line_for_tools(&["todo_write", "present"], 0), "");
    assert_eq!(
        group_line_for_tools(&["write", "write"], 2),
        "Wrote 2 files (2 failed)"
    );
    assert_eq!(
        group_line_for_tools(&["bash", "read"], 1),
        "Ran a command, read a file (1 failed)"
    );
}

#[test]
fn turn_blocks_separate_thinking_preamble_text_and_open_only_latest_group() {
    let user = msg(Role::User, "Собери небольшой проект".to_string());
    let r1 = msg(
        Role::Assistant,
        turn_line(
            "Сначала прочитаю файл и проверю папку.",
            json!([
                {"id":"c1","name":"read","arguments":"{\"file_path\":\"src/a.rs\"}"},
                {"id":"c2","name":"bash","arguments":"{\"description\":\"List files\",\"command\":\"ls\"}"}
            ]),
        ),
    )
    .with_reasoning("Сначала подумаю о структуре проекта");
    let r1_res1 = msg(
        Role::System,
        tool_result("read", "src/a.rs", "1: fn main() {}\n[exit code: 0]"),
    );
    let r1_res2 = msg(
        Role::System,
        tool_result("bash", "List files", "a.rs\n[exit code: 0]"),
    );

    let r2 = msg(
        Role::Assistant,
        turn_line(
            "",
            json!([{"id":"c3","name":"write","arguments":"{\"file_path\":\"src/a.rs\",\"content\":\"fn main() {}\\n\"}"}]),
        ),
    );
    let r2_res1 = msg(
        Role::System,
        tool_result("write", "src/a.rs", "Wrote 15 bytes (1 lines)"),
    );
    let fin = msg(Role::Assistant, "Готово: создал src/a.rs.".to_string());

    let blocks = build_turn_blocks(&[
        user.clone(),
        r1.clone(),
        r1_res1,
        r1_res2,
        r2,
        r2_res1,
        fin.clone(),
    ]);

    assert_eq!(
        blocks.len(),
        6,
        "user, thinking, preamble, group1, group2, final: {blocks:?}"
    );
    assert_eq!(
        blocks[0],
        TurnBlock::Text {
            message_id: user.id(),
            text: "Собери небольшой проект".to_string()
        }
    );
    assert_eq!(
        blocks[1],
        TurnBlock::Thinking {
            message_id: r1.id(),
            text: "Сначала подумаю о структуре проекта".to_string()
        }
    );
    match &blocks[2] {
        TurnBlock::Text { text, .. } => {
            assert_eq!(text, "Сначала прочитаю файл и проверю папку.");
            assert!(!text.contains("⚒") && !text.contains("calls"));
        }
        other => panic!("expected preamble Text block, got {other:?}"),
    }
    let TurnBlock::ToolGroup(g1) = &blocks[3] else {
        panic!("expected first ToolGroup");
    };
    let TurnBlock::ToolGroup(g2) = &blocks[4] else {
        panic!("expected second ToolGroup");
    };
    assert_eq!(g1.anchor, r1.id());
    assert!(!g1.default_open, "earlier group collapsed by default");
    assert!(g2.default_open, "latest group open by default");
    assert_eq!(g1.calls.len(), 2);
    assert_eq!(g1.calls[0].verb, "Read");
    assert_eq!(g1.calls[0].target, "src/a.rs");
    assert_eq!(g1.calls[0].status, CallStatus::Done);
    assert_eq!(g1.calls[1].name, "bash");
    assert_eq!(g1.summary, "Ran a command, read a file", "{g1:#?}");
    assert_eq!(g1.failed_count, 0);
    assert_eq!(g2.calls.len(), 1);
    assert_eq!(g2.calls[0].verb, "Write");
    let expected_size = tessari_chat_core::engines::tool_draft::format_draft_size(
        u64::try_from("fn main() {}\n".len()).expect("fits"),
    );
    assert_eq!(
        g2.calls[0].size_label.as_deref(),
        Some(expected_size.as_str())
    );
    assert_eq!(
        blocks[5],
        TurnBlock::Text {
            message_id: fin.id(),
            text: "Готово: создал src/a.rs.".to_string()
        }
    );
    for b in &blocks {
        if let TurnBlock::Text { text, .. } = b {
            assert!(
                !text.trim_start().starts_with('{'),
                "raw JSON never shown as text"
            );
        }
    }
}

#[test]
fn repeated_identical_calls_are_not_deduplicated() {
    let args = serde_json::to_string(&json!({"file_path":"a.txt","content":"x\n"})).expect("json");
    let calls: Vec<serde_json::Value> = (0..3)
        .map(|i| json!({"id":format!("c{i}"),"name":"write","arguments":args}))
        .collect();
    let turn = msg(Role::Assistant, format!("⚒ {}", json!(calls)));
    let results: Vec<ChatMessage> = (0..3)
        .map(|_| msg(Role::System, tool_result("write", "a.txt", "Wrote 2 bytes")))
        .collect();
    let mut history = vec![turn];
    history.extend(results);
    let blocks = build_turn_blocks(&history);
    assert_eq!(blocks.len(), 1);
    let TurnBlock::ToolGroup(g) = &blocks[0] else {
        panic!("expected ToolGroup");
    };
    assert_eq!(g.calls.len(), 3, "three identical writes stay three rows");
    assert_ne!(g.calls[0].key, g.calls[1].key);
    assert_eq!(g.summary, "Wrote 3 files");
}

#[test]
fn failures_have_named_non_color_status_and_failed_suffix() {
    let turn = msg(
        Role::Assistant,
        turn_line(
            "",
            json!([{"id":"c1","name":"bash","arguments":"{\"command\":\"false\"}"}]),
        ),
    );
    let failed_res = msg(
        Role::System,
        tool_result("bash", "false", "boom\n[exit code: 1]"),
    );
    let blocks = build_turn_blocks(&[turn, failed_res]);
    let TurnBlock::ToolGroup(g) = &blocks[0] else {
        panic!("expected ToolGroup");
    };
    assert_eq!(g.failed_count, 1);
    assert_eq!(g.calls[0].status, CallStatus::Failed);
    assert_eq!(g.calls[0].status.marker(), "\u{2715}");
    assert_eq!(g.calls[0].status.label(), "failed");
    assert!(g.summary.contains("(1 failed)"), "summary: {}", g.summary);
    assert_eq!(CallStatus::Done.marker(), "\u{2713}");
}

#[test]
fn orphan_results_and_legacy_non_json_turns_are_kept_cleanly() {
    let orphan = msg(Role::System, tool_result("list_files", ".", "a.rs\nb.rs"));
    let legacy = msg(Role::Assistant, "⚒ read_file a.txt".to_string());
    let legacy_res = msg(Role::System, tool_result("read_file", "a.txt", "hello"));
    let legacy_id = legacy.id();
    let blocks = build_turn_blocks(&[orphan, legacy, legacy_res]);
    assert_eq!(
        blocks.len(),
        3,
        "orphan group + legacy preamble text + legacy group: {blocks:?}"
    );
    let TurnBlock::ToolGroup(g0) = &blocks[0] else {
        panic!("orphan ToolGroup");
    };
    assert_eq!(g0.calls[0].name, "list_files");
    assert!(!g0.default_open, "first of two groups collapsed");
    match &blocks[1] {
        TurnBlock::Text { message_id, text } => {
            assert_eq!(*message_id, legacy_id);
            assert_eq!(text, "read_file a.txt");
        }
        other => panic!("expected legacy Text block, got {other:?}"),
    }
    let TurnBlock::ToolGroup(g1) = &blocks[2] else {
        panic!("legacy ToolGroup");
    };
    assert_eq!(g1.calls.len(), 1);
    assert_eq!(g1.calls[0].verb, "Read");
    assert_eq!(g1.calls[0].target, "a.txt");
}

#[test]
fn parse_stored_tool_result_keeps_brackets_inside_target() {
    let parsed =
        parse_stored_tool_result("[tool bash echo \"] \" hi] out [x]\nline2").expect("parse");
    assert_eq!(parsed.0, "bash");
    assert_eq!(parsed.2, "out [x]\nline2");
    assert_eq!(parse_stored_tool_result("normal text"), None);
    assert!(is_tool_result_text("[tool read a] "));
    assert_eq!(
        parse_stored_tool_result("[tool read_file src/main.rs] fn main() {}"),
        Some((
            "read_file".to_string(),
            "src/main.rs".to_string(),
            "fn main() {}".to_string()
        ))
    );
    assert_eq!(
        parse_stored_tool_result("[tool list_files] notes/ src/"),
        Some((
            "list_files".to_string(),
            "".to_string(),
            "notes/ src/".to_string()
        ))
    );
    assert_eq!(
        parse_stored_tool_result("[tool read_file] error: not a file"),
        Some((
            "read_file".to_string(),
            "".to_string(),
            "error: not a file".to_string()
        ))
    );
    assert_eq!(parse_stored_tool_result("plain system note"), None);
    assert_eq!(parse_stored_tool_result("[tool loose]"), None);
}

#[test]
fn explicit_group_overrides_beat_default_open_in_both_directions() {
    let mut overrides = HashMap::new();
    let anchor = MessageId::new();
    assert!(!is_group_open(&overrides, anchor, false));
    assert!(is_group_open(&overrides, anchor, true));
    overrides.insert(anchor, true);
    assert!(is_group_open(&overrides, anchor, false));
    overrides.insert(anchor, false);
    assert!(!is_group_open(&overrides, anchor, true));
}

#[test]
fn turn_blocks_strip_raw_tool_call_markup_and_keep_arguments_for_diff() {
    use tessari_chat_core::chats::Role;
    use tessari_chat_types::{ChatId, MessageId};
    let mk = |role, content: String| {
        ChatMessage::new(
            MessageId::new(),
            ChatId::new(),
            role,
            content,
            std::time::SystemTime::now(),
        )
        .expect("msg")
    };
    let preamble = "Checking file.\n<tool_call><function=read_limit><parameter=limit>200</parameter></function></tool_call>";
    let hammer = format!(
        "⚒ {}",
        serde_json::json!({
            "content": preamble,
            "calls": [{"id": "c1", "name": "read", "arguments": "{\"file_path\":\"a.rs\"}"}]
        })
    );
    let m1 = mk(Role::Assistant, hammer);
    let m2 = mk(Role::System, "[tool read a.rs] contents".to_string());
    let m3 = mk(
        Role::Assistant,
        "<tool_call><function=read_limit></function></tool_call>".to_string(),
    );
    let blocks = build_turn_blocks(&[m1, m2, m3]);
    for b in &blocks {
        if let TurnBlock::Text { text, .. } = b {
            assert!(
                !text.contains("<tool_call>") && !text.contains("read_limit"),
                "raw markup leaked: {text}"
            );
        }
    }
    let mut found_args = false;
    for b in &blocks {
        if let TurnBlock::ToolGroup(g) = b {
            for c in &g.calls {
                if c.name == "read" && c.arguments.contains("a.rs") {
                    found_args = true;
                }
            }
        }
    }
    assert!(
        found_args,
        "ToolCallItem must carry call arguments for diff rendering: {blocks:?}"
    );
}

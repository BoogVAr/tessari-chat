use super::*;
use tessari_chat_types::{ChatId, MessageId};

fn make(role: Role, content: &str) -> ChatMessage {
    ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        role,
        content.to_string(),
        std::time::SystemTime::now(),
    )
    .expect("valid message")
}

fn roles(wire: &[WireMessage]) -> Vec<&str> {
    wire.iter().map(|m| m.role.as_str()).collect()
}

#[test]
fn test_legacy_array_tool_turn_binds_results_by_tool_call_id() {
    let messages = vec![
        make(Role::User, "read the file"),
        make(
            Role::Assistant,
            "\u{2692} [{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"a.txt\\\"}\"}]",
        ),
        make(Role::System, "[tool read_file a.txt] file body here"),
        make(Role::Assistant, "done"),
    ];

    let wire = build_wire_messages(&messages);

    assert_eq!(roles(&wire), ["user", "assistant", "tool", "assistant"]);
    let calls = wire[1].tool_calls.as_ref().expect("assistant tool_calls");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "call_1_0");
    assert_eq!(calls[0].kind, "function");
    assert_eq!(calls[0].function.name, "read_file");
    assert_eq!(wire[1].content, None);
    assert_eq!(wire[2].tool_call_id.as_deref(), Some("call_1_0"));
    assert_eq!(wire[2].content.as_deref(), Some("file body here"));
}

#[test]
fn test_preamble_stays_on_assistant_tool_calls_turn() {
    let encoded = encode_tool_turn_record(
        "Checking the folder now.",
        &[(
            "call_x".to_string(),
            "list_files".to_string(),
            "{}".to_string(),
        )],
    );
    assert!(encoded.starts_with("\u{2692} "));
    let messages = vec![
        make(Role::User, "what is here?"),
        make(Role::Assistant, &encoded),
        make(Role::System, "[tool list_files] a.txt"),
    ];

    let wire = build_wire_messages(&messages);

    assert_eq!(roles(&wire), ["user", "assistant", "tool"]);
    assert_eq!(wire[1].content.as_deref(), Some("Checking the folder now."));
    let call = &wire[1].tool_calls.as_ref().expect("calls")[0];
    assert_eq!(call.id, "call_x");
    assert_eq!(wire[2].tool_call_id.as_deref(), Some("call_x"));
}

#[test]
fn test_orphaned_tool_calls_get_synthetic_results_before_next_user_turn() {
    let messages = vec![
        make(Role::User, "first"),
        make(
            Role::Assistant,
            "\u{2692} [{\"id\":\"c0\",\"name\":\"read_file\",\"arguments\":\"{}\"},{\"id\":\"c1\",\"name\":\"list_files\",\"arguments\":\"{}\"}]",
        ),
        make(Role::System, "[tool read_file a.txt] only first result"),
        make(Role::System, "a late note between turns"),
        make(Role::User, "next question"),
    ];

    let wire = build_wire_messages(&messages);

    assert_eq!(
        roles(&wire),
        ["user", "assistant", "tool", "tool", "user", "user"]
    );
    assert_eq!(wire[2].tool_call_id.as_deref(), Some("c0"));
    assert_eq!(wire[3].tool_call_id.as_deref(), Some("c1"));
    assert!(wire[3].content.is_some());
    assert!(wire[4]
        .content
        .as_deref()
        .expect("note text")
        .contains("a late note"));
    assert_eq!(wire[5].content.as_deref(), Some("next question"));
}

#[test]
fn test_late_system_messages_become_user_in_place_not_hoisted() {
    let messages = vec![
        make(Role::System, "base rules"),
        make(Role::User, "hi"),
        make(Role::System, "skills note"),
        make(Role::Assistant, "hello"),
        make(Role::System, "[tool read_file a.txt] orphan legacy output"),
    ];

    let wire = build_wire_messages(&messages);

    assert_eq!(
        roles(&wire),
        ["system", "user", "user", "assistant", "user"]
    );
    assert_eq!(wire[0].content.as_deref(), Some("base rules"));
    assert_eq!(wire[2].content.as_deref(), Some("skills note"));
    assert_eq!(
        wire[4].content.as_deref(),
        Some("[tool read_file a.txt] orphan legacy output")
    );
}

#[test]
fn test_leading_system_messages_merge_into_one_leading_block() {
    let messages = vec![
        make(Role::System, "user system"),
        make(Role::System, "agent system"),
        make(Role::User, "task"),
    ];

    let wire = build_wire_messages(&messages);

    assert_eq!(roles(&wire), ["system", "user"]);
    let sys = wire[0].content.as_deref().expect("system text");
    assert!(sys.contains("user system") && sys.contains("agent system"));
}

#[test]
fn test_wire_arguments_are_always_valid_json_object_strings() {
    for raw in [
        "",
        "   ",
        r#"{"path":"a.txt"}"#,
        "not json",
        "[1,2]",
        r#""plain""#,
    ] {
        let row = format!(
            "\u{2692} [{}]",
            serde_json::json!({"name": "f", "arguments": raw})
        );
        let wire = build_wire_messages(&[
            make(Role::User, "go"),
            make(Role::Assistant, &row),
            make(Role::System, "[tool f] ok"),
        ]);
        let args_str = &wire[1].tool_calls.as_ref().expect("calls")[0]
            .function
            .arguments;
        let parsed: serde_json::Value =
            serde_json::from_str(args_str).expect("arguments must parse as JSON");
        assert!(
            parsed.is_object(),
            "arguments must be a JSON object for input {raw:?}, got {args_str}"
        );
    }
}

#[test]
fn test_empty_tool_output_gets_placeholder_and_bracket_target_keeps_output() {
    let wire = build_wire_messages(&[
        make(Role::User, "run"),
        make(
            Role::Assistant,
            "\u{2692} [{\"name\":\"run_command\",\"arguments\":\"{}\"}]",
        ),
        make(Role::System, "[tool run_command] "),
    ]);
    assert_eq!(wire[2].content.as_deref(), Some("(no tool output)"));

    let wire2 = build_wire_messages(&[
        make(Role::User, "run"),
        make(
            Role::Assistant,
            "\u{2692} [{\"name\":\"run_command\",\"arguments\":\"{}\"}]",
        ),
        make(
            Role::System,
            "[tool run_command echo \"] \" x] actual output\nline2",
        ),
    ]);
    assert_eq!(wire2[2].content.as_deref(), Some("actual output\nline2"));
}

#[test]
fn test_swapped_results_of_different_tools_reorder_to_match_their_calls() {
    let messages = vec![
        make(Role::User, "read both"),
        make(
            Role::Assistant,
            "\u{2692} [{\"id\":\"c_read\",\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"a.txt\\\"}\"},{\"id\":\"c_list\",\"name\":\"list_files\",\"arguments\":\"{}\"}]",
        ),
        make(Role::System, "[tool list_files] LIST_RESULT"),
        make(Role::System, "[tool read_file a.txt] READ_RESULT"),
    ];
    let wire = build_wire_messages(&messages);
    assert_eq!(roles(&wire), ["user", "assistant", "tool", "tool"]);
    assert_eq!(wire[2].tool_call_id.as_deref(), Some("c_read"));
    assert_eq!(wire[2].content.as_deref(), Some("READ_RESULT"));
    assert_eq!(wire[3].tool_call_id.as_deref(), Some("c_list"));
    assert_eq!(wire[3].content.as_deref(), Some("LIST_RESULT"));
}

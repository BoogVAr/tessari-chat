use crate::app::{AppState, Message, StreamingReply};
use crate::tool_blocks::{CallStatus, TurnBlock};

use super::{build_live_turn_blocks, compact_target_label, draft_size_label, estimate_tokens};

fn reply_after(updates: Vec<Message>) -> StreamingReply {
    let mut st = AppState::default();
    st.update(Message::ReplyStarted);
    for m in updates {
        st.update(m);
    }
    st.streaming.expect("streaming active after ReplyStarted")
}

#[test]
fn w2ux_live_chronology_preamble_before_group_and_two_rounds_only_last_open() {
    let reply = reply_after(vec![
        Message::ReplyReasoning {
            delta: "First think".to_string(),
        },
        Message::ReplyToken {
            delta: "Preamble A".to_string(),
        },
        Message::ReplyTool {
            name: "read".to_string(),
            target: "a.rs".to_string(),
            arguments: r#"{"file_path":"a.rs"}"#.to_string(),
        },
        Message::ReplyToolFinished {
            name: "read".to_string(),
            output: "file body".to_string(),
            failed: false,
        },
        Message::ReplyToken {
            delta: "Preamble B".to_string(),
        },
        Message::ReplyTool {
            name: "bash".to_string(),
            target: "ls".to_string(),
            arguments: r#"{"command":"ls"}"#.to_string(),
        },
    ]);
    let blocks = build_live_turn_blocks(&reply);
    let pos_text_a = blocks
        .iter()
        .position(|b| matches!(b, TurnBlock::Text { text, .. } if text.contains("Preamble A")))
        .expect("preamble A Text block present before tools");
    let group_positions: Vec<usize> = blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| matches!(b, TurnBlock::ToolGroup(_)).then_some(i))
        .collect();
    assert_eq!(
        group_positions.len(),
        2,
        "two tool rounds -> two ToolGroups"
    );
    assert!(
        pos_text_a < group_positions[0],
        "preamble Text must render BEFORE its ToolGroup, got order {:?}",
        blocks
            .iter()
            .map(|b| format!("{b:?}"))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    let groups: Vec<&crate::tool_blocks::ToolGroup> = blocks
        .iter()
        .filter_map(|b| match b {
            TurnBlock::ToolGroup(g) => Some(g),
            _ => None,
        })
        .collect();
    assert!(
        !groups[0].default_open,
        "older completed group collapsed by default"
    );
    assert!(groups[1].default_open, "last active group open by default");
    assert_eq!(groups[0].calls[0].status, CallStatus::Done);
    assert_eq!(groups[1].calls[0].status, CallStatus::Pending);
}

#[test]
fn w2ux_live_tool_finished_sets_real_per_call_status_not_last_row_heuristic() {
    let reply = reply_after(vec![
        Message::ReplyTool {
            name: "read".to_string(),
            target: "a.rs".to_string(),
            arguments: r#"{"file_path":"a.rs"}"#.to_string(),
        },
        Message::ReplyTool {
            name: "read".to_string(),
            target: "b.rs".to_string(),
            arguments: r#"{"file_path":"b.rs"}"#.to_string(),
        },
        Message::ReplyToolFinished {
            name: "read".to_string(),
            output: "first file content".to_string(),
            failed: false,
        },
    ]);
    let blocks = build_live_turn_blocks(&reply);
    let g = blocks
        .iter()
        .find_map(|b| match b {
            TurnBlock::ToolGroup(g) => Some(g),
            _ => None,
        })
        .expect("one tool group for round");
    assert_eq!(
        g.calls[0].status,
        CallStatus::Done,
        "finished first call is Done"
    );
    assert_eq!(
        g.calls[1].status,
        CallStatus::Pending,
        "still-running second call is Pending from real completion, not last-row heuristic"
    );

    let mut st = AppState::default();
    st.update(Message::ReplyStarted);
    for (name, tgt) in [("read", "a.rs"), ("read", "b.rs")] {
        st.update(Message::ReplyTool {
            name: name.to_string(),
            target: tgt.to_string(),
            arguments: format!("{{\"file_path\":\"{tgt}\"}}"),
        });
    }
    st.update(Message::ReplyToolFinished {
        name: "read".to_string(),
        output: "first file content".to_string(),
        failed: false,
    });
    st.update(Message::ReplyToolFinished {
        name: "read".to_string(),
        output: "error: missing file".to_string(),
        failed: true,
    });
    let st_blocks = build_live_turn_blocks(st.streaming.as_ref().expect("streaming"));
    let g2 = st_blocks
        .iter()
        .find_map(|b| match b {
            TurnBlock::ToolGroup(g) => Some(g),
            _ => None,
        })
        .expect("group");
    assert_eq!(g2.calls[1].status, CallStatus::Failed);
    assert_eq!(g2.failed_count, 1);
}

#[test]
fn w2ux_live_draft_metrics_gate_bytes_lines_and_compact_target() {
    assert_eq!(draft_size_label("read", 0, 0), None);
    assert_eq!(draft_size_label("read", 40_000, 100), None);
    assert_eq!(draft_size_label("write", 0, 1), None);
    let w = draft_size_label("write", 1_500, 10).expect("write shows real size");
    assert!(
        w.contains("KB") && w.contains("10 lines") && !w.contains("0 KB"),
        "{w}"
    );
    let single = draft_size_label("edit", 50, 1).expect("edit shows small byte size");
    assert!(
        !single.contains("lines"),
        "single-line draft omits line count: {single}"
    );

    let long_path = "/opt/work/code/tessari-ai/projects/tessari-chat/deep/nested/folder/hierarchy/src/final_file.rs";
    let compact = compact_target_label(long_path);
    assert!(
        compact.contains("final_file.rs") && compact.chars().count() < long_path.chars().count(),
        "compact target keeps filename and shrinks left prefix: {compact}"
    );

    let reply = reply_after(vec![Message::ReplyToolDraft {
        index: 0,
        name: "read".to_string(),
        target: long_path.to_string(),
        bytes: 0,
        lines: 0,
        tail: String::new(),
    }]);
    let blocks = build_live_turn_blocks(&reply);
    let item = blocks
        .iter()
        .find_map(|b| match b {
            TurnBlock::ToolGroup(g) => g.calls.first(),
            _ => None,
        })
        .expect("active draft represented inside a ToolGroup, not grey orphan box");
    assert_eq!(
        item.size_label, None,
        "read draft never renders 0 KB or byte size"
    );
    assert!(
        item.target.contains("final_file.rs"),
        "draft target keeps filename: {}",
        item.target
    );
}

#[test]
fn w2ux_token_estimate_script_aware_and_chunk_invariant() {
    let ascii_est = estimate_tokens(&"a".repeat(40));
    assert!(
        (8..=16).contains(&ascii_est),
        "40 ASCII chars ~10 tokens by script, not 40 chunks: {ascii_est}"
    );
    let cyr_est = estimate_tokens(&"\u{44f}".repeat(40));
    assert!(
        cyr_est > ascii_est && cyr_est < 40,
        "Cyrillic denser than ASCII yet below 1 token/char: cyr={cyr_est} ascii={ascii_est}"
    );

    let whole = "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{43c}\u{438}\u{440} hello world \u{44d}\u{442}\u{43e} \u{43f}\u{440}\u{43e}\u{432}\u{435}\u{440}\u{43a}\u{430} \u{442}\u{43e}\u{43a}\u{435}\u{43d}\u{43e}\u{432}";
    let mut one_shot = AppState::default();
    one_shot.update(Message::ReplyStarted);
    one_shot.update(Message::ReplyToken {
        delta: whole.to_string(),
    });
    let t_one = one_shot.streaming.as_ref().map(|r| r.tokens);

    let mut chunked = AppState::default();
    chunked.update(Message::ReplyStarted);
    for ch in whole.chars() {
        chunked.update(Message::ReplyToken {
            delta: ch.to_string(),
        });
    }
    let t_chunk = chunked.streaming.as_ref().map(|r| r.tokens);
    assert_eq!(
        t_one, t_chunk,
        "token estimate must not depend on SSE chunk boundaries"
    );
}

#[test]
fn w2ux_reply_token_and_usage_math_sums_rounds_without_saturating_zero() {
    let mut st = AppState::default();
    st.update(Message::ReplyStarted);
    st.update(Message::ReplyReasoning {
        delta: "\u{420}\u{430}\u{441}\u{441}\u{443}\u{436}\u{434}\u{435}\u{43d}\u{438}\u{435} \u{43c}\u{43e}\u{434}\u{435}\u{43b}\u{438} \u{43e} \u{437}\u{430}\u{434}\u{430}\u{447}\u{435}".to_string(),
    });
    let thinking_tokens = st.streaming.as_ref().map(|r| r.tokens).unwrap_or(0);
    assert!(
        thinking_tokens > 0,
        "thinking work is reflected in live output estimate"
    );

    st.update(Message::ReplyToken {
        delta: "\u{41e}\u{442}\u{432}\u{435}\u{442}".to_string(),
    });
    st.update(Message::ReplyUsage {
        prompt_tokens: 500,
        completion_tokens: 100,
        reasoning_tokens: 80,
    });
    {
        let r = st.streaming.as_ref().expect("streaming after round 1");
        assert_eq!(r.tokens, 100, "reported completion replaces round estimate");
        assert_eq!(r.visible_tokens(), 20, "visible tokens = 100 - 80");
    }
    st.update(Message::ReplyUsage {
        prompt_tokens: 900,
        completion_tokens: 50,
        reasoning_tokens: 30,
    });
    let r2 = st.streaming.as_ref().expect("streaming after round 2");
    assert_eq!(
        r2.tokens, 150,
        "completion tokens sum across rounds, not max()"
    );
    assert_eq!(
        r2.reasoning_tokens, 110,
        "reasoning tokens sum across rounds"
    );
    assert_eq!(
        r2.visible_tokens(),
        40,
        "visible = sum(completion) - sum(reasoning), never saturating max - sum(reasoning)"
    );
    assert_eq!(
        st.session_tokens.0, 900,
        "context input = latest prompt_tokens"
    );
}

#[test]
fn w2ux_target_from_args_left_compacts_long_read_path_and_keeps_line_range() {
    let long_path = "/opt/work/code/tessari-ai/projects/tessari-chat/deep/nested/folder/hierarchy/src/final_file.rs";
    let args = format!("{{\"file_path\":\"{long_path}\",\"offset\":10,\"limit\":20}}");
    let t = crate::tool_blocks::target_from_args("read", &args);
    assert!(
        t.contains("final_file.rs"),
        "filename must stay visible: {t}"
    );
    assert!(t.contains("29"), "line range must survive: {t}");
    assert!(
        t.chars().count() < long_path.chars().count(),
        "long path must be compacted, got {t}"
    );
}

#[test]
fn w2ux_write_size_label_never_returns_zero_kb_for_empty_body() {
    assert_eq!(
        crate::tool_blocks::write_size_label("write", r#"{"file_path":"a","content":""}"#),
        None
    );
}

#[test]
fn w2ux_source_live_view_uses_shared_tree_and_drops_maxw_640_and_flat_tool_list() {
    let root_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/views/root");
    let mut root_src = String::new();
    let mut stack = vec![root_dir];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("read_dir {dir:?}: {e}")) {
            let entry = entry.unwrap_or_else(|e| panic!("dir entry: {e}"));
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                root_src.push_str(
                    &std::fs::read_to_string(&path)
                        .unwrap_or_else(|e| panic!("read {path:?}: {e}")),
                );
                root_src.push('\n');
            }
        }
    }

    assert!(
        !root_src.contains("reply.tools_used.iter()"),
        "live rendering must not render the ad-hoc flat tools_used dot list"
    );
    assert!(
        !root_src.contains("reply.live_drafts.iter()")
            && !root_src.contains("for draft in &reply.live_drafts"),
        "live rendering must not render orphan grey live_drafts boxes"
    );
    let view_src = include_str!("../views/tool_blocks_view.rs");
    assert!(
        !view_src.contains("max_w(px(640.0))"),
        "thinking and tool group containers must be full width (no 640px cap)"
    );
}

//! Bounded untrusted `mcp__` results, unknown route refusal, and 37 built-in catalog guard.

#[path = "mcp_loop_common/mod.rs"]
mod common;

use common::{
    assert_wire_adjacency, make_env, read_events, text_turn, tool_content_for, tool_turn,
};
use futures::StreamExt;
use tessari_chat_infrastructure::tools::tool_specs;
use tessari_chat_ui::views::ChatStore;
use tessari_chat_ui::{ComposerEffort, ComposerMode};

#[tokio::test]
async fn mcp_loop_big_output_untrusted_bounded_and_unknown_route_and_specs_37() {
    assert_eq!(
        tool_specs().len(),
        37,
        "built-in tool_specs() must remain 37"
    );
    // Big output bounded to 32,000 chars (not generic 8 KiB prune), control chars stripped, wrapper intact.
    {
        let env = make_env(
            vec![
                tool_turn("call_big", "mcp__mcp-e2e__big", "{}"),
                text_turn("big summary"),
            ],
            false,
        )
        .await;
        let stream = env.store.stream_reply(
            env.chat_id,
            "run big".to_string(),
            Vec::new(),
            ComposerMode::Auto,
            ComposerEffort::High,
            None,
        );
        let events = tokio::time::timeout(
            std::time::Duration::from_secs(25),
            stream.collect::<Vec<_>>(),
        )
        .await
        .unwrap_or_else(|_| panic!("big stream timed out"));
        assert!(events.iter().all(Result::is_ok));
        let bodies: Vec<serde_json::Value> = env.http.bodies.try_iter().collect();
        assert_wire_adjacency(&bodies[1]);
        let content = tool_content_for(&bodies[1], "call_big");
        let n_chars = content.chars().count();
        assert!(
            n_chars <= 32_000,
            "MCP result content must be <=32,000 chars incl wrapper, got {n_chars}"
        );
        assert!(
            n_chars >= 31_000,
            "MCP result must not be squashed by generic 8 KiB prune, got {n_chars}"
        );
        assert!(content.contains("truncated"), "truncation marker present");
        assert!(content.contains("MCP tool result (untrusted external data"));
        assert!(!content.contains('\u{0}') && !content.contains('\u{7}'));
        let _ = env.mgr.shutdown().await;
    }

    // Unknown mcp__ name hallucinated by model -> bound error row, 0 fixture calls, adjacency preserved.
    {
        let env = make_env(
            vec![
                tool_turn("call_unknown", "mcp__mcp-e2e__does_not_exist", "{}"),
                text_turn("unknown summary"),
            ],
            false,
        )
        .await;
        let stream = env.store.stream_reply(
            env.chat_id,
            "run nonexistent".to_string(),
            Vec::new(),
            ComposerMode::Auto,
            ComposerEffort::High,
            None,
        );
        let events = tokio::time::timeout(
            std::time::Duration::from_secs(25),
            stream.collect::<Vec<_>>(),
        )
        .await
        .unwrap_or_else(|_| panic!("unknown route stream timed out"));
        assert!(events.iter().all(Result::is_ok));
        let total_calls: usize = read_events(&env.log_path)
            .iter()
            .filter(|e| e["event"] == "tools_call")
            .count();
        assert_eq!(
            total_calls, 0,
            "unknown route must never dispatch to MCP server"
        );
        let bodies: Vec<serde_json::Value> = env.http.bodies.try_iter().collect();
        assert_wire_adjacency(&bodies[1]);
        let content = tool_content_for(&bodies[1], "call_unknown");
        assert!(
            content.contains("error: unknown MCP tool"),
            "exact unknown MCP refusal, got {content}"
        );
        assert!(content.contains("does_not_exist"));
        let _ = env.mgr.shutdown().await;
    }
}

//! Worker birth-site integration tests for hooks on real StorageStore (part 1).

use serde_json::json;
use tessari_chat_storage::Storage;
use tessari_chat_types::ChatId;
use tessari_chat_ui::tool_blocks::{build_turn_blocks, TurnBlock};
use tessari_chat_ui::views::{ChatStore, StreamEvent};
use tessari_chat_ui::ComposerMode;

use super::hook_test_support::*;

async fn chat_rows_for_hook(storage: &Storage, chat_id: ChatId) -> (usize, usize, Vec<String>) {
    let chat = storage
        .chats()
        .get_chat(chat_id)
        .await
        .unwrap_or_else(|e| panic!("get chat: {e}"));
    let mut hook_rows = 0;
    let mut blocked_system = 0;
    let mut hook_bodies = Vec::new();
    for m in chat.messages() {
        if m.content().contains("[plugin hook blocked prompt]") {
            blocked_system += 1;
        }
        if let Some((name, target, out)) =
            tessari_chat_ui::tool_blocks::parse_stored_tool_result(m.content())
        {
            if name == "plugin_hook" {
                hook_rows += 1;
                hook_bodies.push(format!("{target} :: {out}"));
            }
        }
    }
    (hook_rows, blocked_system, hook_bodies)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg6_unregistered_or_disabled_plugin_hooks_never_run() {
    let t = TempDir::new("isolation");
    let storage = open_storage(&t.0.join("db")).await;
    let cwd = t.0.join("work");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("mkdir cwd: {e}"));
    let plug = t.0.join("outside-hook-plugin");
    make_hook_plugin(
        &plug,
        "isopack",
        json!({"version":1,"hooks":[{
            "id":"iso-deny","event":"UserPromptSubmit",
            "when":{"type":"text_matches","field":"prompt","pattern":"secret-hook-prompt","mode":"contains"},
            "then":[{"type":"deny","reason":"denied by linked pack"}]
        }]}),
    );
    let engine = RecordingEngine::new(vec![]);
    let store = build_store(&t.0, &storage, engine.clone());

    assert_eq!(
        store.refresh_hook_runtime().await,
        0,
        "unlinked plugin folder yields zero active hooks"
    );
    let chat0 = new_chat_with_dir(&storage, &cwd).await;
    run_turn(&store, chat0.id(), "secret-hook-prompt", ComposerMode::Auto).await;
    assert_eq!(
        engine.call_count(),
        1,
        "unconnected plugin must not block model"
    );
    let (h0, b0, _) = chat_rows_for_hook(&storage, chat0.id()).await;
    assert_eq!(
        (h0, b0),
        (0, 0),
        "unconnected plugin produced no hook rows or block rows"
    );

    let ov = store
        .register_external_plugin(plug.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("register external plugin: {e}"));
    let pid = ov.plugins[0].id.clone();
    assert!(
        store.refresh_hook_runtime().await > 0,
        "linked enabled plugin loads active rules"
    );

    let chat1 = new_chat_with_dir(&storage, &cwd).await;
    run_turn(&store, chat1.id(), "secret-hook-prompt", ComposerMode::Auto).await;
    assert_eq!(
        engine.call_count(),
        1,
        "positive control: linked active plugin hook DOES block model before call"
    );
    let (_, b1, _) = chat_rows_for_hook(&storage, chat1.id()).await;
    assert_eq!(b1, 1, "blocked prompt system row persisted when active");

    store
        .set_plugin_enabled(pid, false)
        .await
        .unwrap_or_else(|e| panic!("disable plugin: {e}"));
    assert_eq!(
        store.refresh_hook_runtime().await,
        0,
        "disabled plugin has zero active hook rules"
    );
    let chat2 = new_chat_with_dir(&storage, &cwd).await;
    run_turn(&store, chat2.id(), "secret-hook-prompt", ComposerMode::Auto).await;
    assert_eq!(
        engine.call_count(),
        2,
        "disabled plugin must not block model"
    );
    let (h2, b2, _) = chat_rows_for_hook(&storage, chat2.id()).await;
    assert_eq!(
        (h2, b2),
        (0, 0),
        "disabled plugin produces zero hook side effects"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg6_user_prompt_submit_context_once_and_in_standing_requests() {
    let t = TempDir::new("upctx");
    let storage = open_storage(&t.0.join("db")).await;
    let cwd = t.0.join("work");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let plug = t.0.join("hook-plugin");
    make_hook_plugin(
        &plug,
        "ctxpack",
        json!({"version":1,"hooks":[{
            "id":"up-once","event":"UserPromptSubmit",
            "when":{"type":"text_matches","field":"prompt","pattern":"deploy","mode":"contains"},
            "then":[{"type":"inject_context","text":"HOOK_STANDING_CONTEXT_NOTE"}]
        }]}),
    );
    let engine = RecordingEngine::new(vec![
        tool_turn("c1", "glob", r#"{"pattern":"*.rs"}"#),
        text_turn("done answer"),
    ]);
    let store = build_store(&t.0, &storage, engine.clone());
    store
        .register_external_plugin(plug.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("link: {e}"));
    store.refresh_hook_runtime().await;

    let chat = new_chat_with_dir(&storage, &cwd).await;
    run_turn(&store, chat.id(), "deploy now please", ComposerMode::Auto).await;

    assert_eq!(
        engine.call_count(),
        2,
        "two model rounds (tool call + final text) expected"
    );
    assert!(
        engine
            .request_text(0)
            .contains("HOOK_STANDING_CONTEXT_NOTE"),
        "hook context reaches round 1 standing texts"
    );
    assert!(
        engine
            .request_text(1)
            .contains("HOOK_STANDING_CONTEXT_NOTE"),
        "hook context present in round 2 standing texts"
    );
    let fires = store
        .hook_audit_snapshot()
        .into_iter()
        .filter(|a| a.event == "UserPromptSubmit" && a.rule_id == "up-once" && a.matched)
        .count();
    assert_eq!(
        fires, 1,
        "UserPromptSubmit must fire ONCE per user turn even over multiple rounds"
    );

    let (_, _, bodies) = chat_rows_for_hook(&storage, chat.id()).await;
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("ctxpack:up-once") && b.contains("HOOK_STANDING_CONTEXT_NOTE")),
        "hook context also shown in chat as hook message rows: {bodies:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg6_user_prompt_submit_deny_blocks_model_and_terminates_stream() {
    let t = TempDir::new("updeny");
    let storage = open_storage(&t.0.join("db")).await;
    let cwd = t.0.join("work");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let plug = t.0.join("deny-plugin");
    make_hook_plugin(
        &plug,
        "denypack",
        json!({"version":1,"hooks":[{
            "id":"up-block","event":"UserPromptSubmit",
            "when":{"type":"text_matches","field":"prompt","pattern":"FORBID","mode":"contains"},
            "then":[{"type":"deny","reason":"hook policy refused prompt"}]
        }]}),
    );
    let engine = RecordingEngine::new(vec![]);
    let store = build_store(&t.0, &storage, engine.clone());
    store
        .register_external_plugin(plug.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("link: {e}"));
    store.refresh_hook_runtime().await;

    let chat = new_chat_with_dir(&storage, &cwd).await;
    let events = run_turn(&store, chat.id(), "please FORBID this", ComposerMode::Auto).await;
    assert_eq!(
        engine.call_count(),
        0,
        "denied prompt must never reach the model engine"
    );
    assert!(
        events.iter().any(|e| matches!(e, StreamEvent::Chat(_))),
        "worker emitted fresh chat state before clean end"
    );

    let chat_after = storage
        .chats()
        .get_chat(chat.id())
        .await
        .unwrap_or_else(|e| panic!("get chat: {e}"));
    let blocks = build_turn_blocks(chat_after.messages());
    let mut found_blocked_hook = false;
    for b in &blocks {
        if let TurnBlock::ToolGroup(g) = b {
            for c in &g.calls {
                if c.name == "plugin_hook" {
                    let item_label = tessari_chat_ui::tool_blocks::hook_row_status_label(c);
                    assert_eq!(
                        item_label, "blocked",
                        "hook block row label must be blocked"
                    );
                    assert!(
                        c.output.contains("hook policy refused prompt"),
                        "hook row body shows hook returned reason"
                    );
                    found_blocked_hook = true;
                }
            }
        }
    }
    assert!(
        found_blocked_hook,
        "chat blocks include plugin_hook ToolGroup entry for denied prompt"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg6_session_start_fires_once_per_chat() {
    let t = TempDir::new("ss");
    let storage = open_storage(&t.0.join("db")).await;
    let cwd = t.0.join("work");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let plug = t.0.join("ss-plugin");
    make_hook_plugin(
        &plug,
        "sspack",
        json!({"version":1,"hooks":[{
            "id":"ss1","event":"SessionStart",
            "when":{"not":{"type":"flag_set","flag":"never_set_flag"}},
            "then":[{"type":"inject_context","text":"SESSION_BOOTSTRAP_HOOK_NOTE"}]
        }]}),
    );
    let engine = RecordingEngine::new(vec![]);
    let store = build_store(&t.0, &storage, engine.clone());
    store
        .register_external_plugin(plug.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("link: {e}"));
    store.refresh_hook_runtime().await;

    let chat1 = new_chat_with_dir(&storage, &cwd).await;
    run_turn(&store, chat1.id(), "first turn", ComposerMode::Auto).await;
    run_turn(
        &store,
        chat1.id(),
        "second turn same chat",
        ComposerMode::Auto,
    )
    .await;
    assert!(
        engine
            .request_text(0)
            .contains("SESSION_BOOTSTRAP_HOOK_NOTE"),
        "SessionStart context in first turn standing texts"
    );

    let chat2 = new_chat_with_dir(&storage, &cwd).await;
    run_turn(
        &store,
        chat2.id(),
        "new chat first turn",
        ComposerMode::Auto,
    )
    .await;
    let fires = store
        .hook_audit_snapshot()
        .into_iter()
        .filter(|a| a.event == "SessionStart" && a.rule_id == "ss1" && a.matched)
        .count();
    assert_eq!(
        fires, 2,
        "SessionStart fires once per chat (1 for chat1 across 2 turns + 1 for chat2)"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg6_pre_tool_use_deny_blocks_write_before_approval_and_mode_gate_stays() {
    let t = TempDir::new("pre");
    let storage = open_storage(&t.0.join("db")).await;
    let cwd = t.0.join("work");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let plug = t.0.join("pre-plugin");
    make_hook_plugin(
        &plug,
        "prepack",
        json!({"version":1,"hooks":[{
            "id":"pre-write","event":"PreToolUse","matcher":"Write",
            "when":{"type":"text_matches","field":"file_path","pattern":"protected.txt","mode":"contains"},
            "then":[{"type":"deny","reason":"hook protected path"}]
        }]}),
    );
    let protected_path = cwd.join("protected.txt").to_string_lossy().into_owned();
    let engine = RecordingEngine::new(vec![
        tool_turn(
            "c1",
            "write",
            &json!({"file_path":protected_path,"content":"payload"}).to_string(),
        ),
        text_turn("after write attempt"),
    ]);
    let store = build_store(&t.0, &storage, engine.clone());
    store
        .register_external_plugin(plug.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("link: {e}"));
    store.refresh_hook_runtime().await;

    let chat = new_chat_with_dir(&storage, &cwd).await;
    let events = run_turn(&store, chat.id(), "write file", ComposerMode::AskFirst).await;
    assert!(
        !std::path::Path::new(&protected_path).exists(),
        "hook denied write tool never touched disk"
    );
    assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolFinished { name, failed, .. } if name == "write" && *failed)), "denied write emitted ToolFinished failed=true without waiting for approval");

    // Mode gate non-bypass: hook does not match modegate.txt, mode ReadOnly must still refuse write.
    let modegate_path = cwd.join("modegate.txt").to_string_lossy().into_owned();
    if let Ok(mut q) = engine.scripts.lock() {
        q.push_back(tool_turn(
            "c2",
            "write",
            &json!({"file_path":modegate_path,"content":"x"}).to_string(),
        ));
        q.push_back(text_turn("after modegate"));
    }
    let chat2 = new_chat_with_dir(&storage, &cwd).await;
    let events2 = run_turn(
        &store,
        chat2.id(),
        "write in readonly",
        ComposerMode::ReadOnly,
    )
    .await;
    assert!(
        !std::path::Path::new(&modegate_path).exists(),
        "mode gate still denies write in ReadOnly"
    );
    assert!(events2.iter().any(|e| matches!(e, StreamEvent::ToolFinished { failed, output, .. } if *failed && output.contains("Read only mode"))), "mode refusal text preserved (not hook allow bypass)");
}

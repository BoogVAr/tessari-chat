//! W5 GPUI window tests: hook message blocks in chat, notice banner mapping and stream quiescence.

use std::sync::Arc;
use std::time::SystemTime;

use gpui::{px, size, TestAppContext, VisualTestContext};
use tessari_chat_core::chats::{Chat, ChatMessage, Role};
use tessari_chat_types::MessageId;

use super::{stream_event_to_message, ChatStore, RootView, StreamEvent};
use crate::app::Message;
use crate::tool_blocks::{
    build_turn_blocks, format_hook_chat_row, hook_chat_row_body, hook_row_status_label, TurnBlock,
};
use crate::views::test_store::{self, FakeStore};

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn chat_with_hook_rows(rows: Vec<String>) -> Chat {
    let chat_id = tessari_chat_types::ChatId::new();
    let now = SystemTime::now();
    let mut messages = vec![ChatMessage::new(
        MessageId::new(),
        chat_id,
        Role::User,
        "run task".to_string(),
        now,
    )
    .unwrap_or_else(|e| panic!("msg user: {e}"))];
    for r in rows {
        messages.push(
            ChatMessage::new(MessageId::new(), chat_id, Role::System, r, now)
                .unwrap_or_else(|e| panic!("msg system: {e}")),
        );
    }
    Chat::from_parts(
        chat_id,
        "Hook test chat".to_string(),
        now,
        now,
        messages,
        None,
        None,
    )
}

#[gpui::test]
fn pg6_hook_chat_blocks_render_hook_verb_and_noncolor_status(cx: &mut TestAppContext) {
    let blocked_row = format_hook_chat_row(
        "pack:deny-rule",
        &hook_chat_row_body("PreToolUse", "blocked", "dangerous write refused by hook"),
    );
    let fired_row = format_hook_chat_row(
        "pack:note-rule",
        &hook_chat_row_body("PostToolUse", "context", "extra hook guidance for model"),
    );
    let chat = chat_with_hook_rows(vec![blocked_row, fired_row]);
    let blocks = build_turn_blocks(chat.messages());
    let groups: Vec<&crate::tool_blocks::ToolGroup> = blocks
        .iter()
        .filter_map(|b| match b {
            TurnBlock::ToolGroup(g) => Some(g),
            _ => None,
        })
        .collect();
    assert!(!groups.is_empty(), "hook rows grouped into ToolGroup");
    let all_calls: Vec<_> = groups.iter().flat_map(|g| g.calls.iter()).collect();
    assert_eq!(all_calls.len(), 2, "two hook calls rendered");
    assert!(
        all_calls.iter().all(|c| c.verb == "Hook fired"),
        "hook row verb label is Hook fired: {:?}",
        all_calls.iter().map(|c| c.verb.clone()).collect::<Vec<_>>()
    );
    assert!(all_calls
        .iter()
        .any(|c| hook_row_status_label(c) == "blocked"
            && c.output.contains("dangerous write refused by hook")));
    assert!(all_calls.iter().any(|c| hook_row_status_label(c) == "fired"
        && c.output.contains("extra hook guidance for model")));
    assert!(
        groups.iter().any(|g| g.summary.contains("hook")),
        "group summary names hook activity: {}",
        groups[0].summary
    );

    let anchor = groups[0].anchor;
    let first_key = groups[0].calls[0].key.clone();
    let chat_id = chat.id();
    let store = Arc::new(FakeStore {
        chats: vec![chat],
        ..Default::default()
    });
    let store_for_state = store.clone();
    let dyn_store: Arc<dyn ChatStore> = store;
    cx.update(gpui_component::init);
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(dyn_store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Chats), cx);
        v.dispatch(Message::SelectChat(chat_id), cx);
        v.state.chats = store_for_state.chats.clone();
        v.state.current = Some(chat_id);
        cx.notify();
    });
    vtc.run_until_parked();
    vtc.simulate_resize(size(px(1280.0), px(900.0)));
    draw_now(vtc);
    let group_bounds = vtc.debug_bounds(Box::leak(format!("tool-group-{anchor}").into_boxed_str()));
    assert!(
        group_bounds.is_some(),
        "hook tool group visible in rendered chat window"
    );
    let row_bounds = vtc.debug_bounds(Box::leak(format!("tool-row-{first_key}").into_boxed_str()));
    assert!(
        row_bounds.is_some(),
        "hook row visible inside expanded group in window"
    );
    let _ = view;
}

#[gpui::test]
fn pg6_stream_event_hook_notice_maps_to_non_error_status_notice(cx: &mut TestAppContext) {
    let (msg, is_err) = stream_event_to_message(Ok(StreamEvent::PluginHookNotice(
        "Hook pack:r1 returned context".to_string(),
    )));
    assert!(!is_err, "hook notice is not a stream error");
    assert!(
        matches!(&msg, Message::SkillStatusNotice(Some(s)) if s.contains("Hook pack:r1 returned context"))
    );

    let store = Arc::new(FakeStore {
        chats: vec![test_store::sample_chat(2)],
        ..Default::default()
    });
    let dyn_store: Arc<dyn ChatStore> = store;
    cx.update(gpui_component::init);
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(dyn_store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.dispatch(msg, cx);
    });
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.skill_status_notice.clone()),
        Some("Hook pack:r1 returned context".to_string()),
        "hook notice stored in non-error status notice state"
    );
}

#[gpui::test]
fn pg6_stream_close_after_early_hook_return_clears_streaming_flag(cx: &mut TestAppContext) {
    let store = Arc::new(FakeStore {
        chats: vec![test_store::sample_chat(2)],
        ..Default::default()
    });
    let dyn_store: Arc<dyn ChatStore> = store;
    cx.update(gpui_component::init);
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(dyn_store, window, cx));
    vtc.run_until_parked();
    vtc.simulate_resize(size(px(1200.0), px(800.0)));
    draw_now(vtc);

    vtc.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.composer.update(cx, |i, cx| {
                i.set_value("please compact or block prompt".to_string(), window, cx)
            });
            v.dispatch(
                Message::DraftChanged("please compact or block prompt".to_string()),
                cx,
            );
            v.send_draft(window, cx);
        });
    });
    vtc.run_until_parked();
    vtc.run_until_parked();
    assert!(
        view.read_with(vtc, |v, _| v.state.streaming.is_none()),
        "state.streaming is None after stream closes"
    );
    assert!(
        view.read_with(vtc, |v, _| v.active_turn_chat.is_none()),
        "active_turn_chat cleared after quiescence"
    );
}

//! W1 TDD RED window test: after stream error, turn quiescence reloads chat from store.

use std::sync::Arc;
use std::time::SystemTime;

use gpui::{TestAppContext, VisualTestContext};
use tessari_chat_core::chats::{Chat, ChatMessage, Role};
use tessari_chat_types::{ChatId, MessageId};

use super::RootView;
use crate::app::Message;
use crate::views::test_store::FakeStore;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn chat_with(user_only: bool, id: ChatId) -> Chat {
    let now = SystemTime::now();
    let mut msgs = vec![ChatMessage::new(
        MessageId::new(),
        id,
        Role::User,
        "user question".to_string(),
        now,
    )
    .expect("u")];
    if !user_only {
        msgs.push(
            ChatMessage::new(
                MessageId::new(),
                id,
                Role::Assistant,
                "assistant tool turn".to_string(),
                now,
            )
            .expect("a1"),
        );
        msgs.push(
            ChatMessage::new(
                MessageId::new(),
                id,
                Role::Assistant,
                "Partial answer before drop".to_string(),
                now,
            )
            .expect("a2"),
        );
    }
    Chat::from_parts(id, "Recover chat".to_string(), now, now, msgs, None, None)
}

#[test]
fn w1ux_turn_quiescence_after_error_reloads_messages_from_store() {
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let id = ChatId::new();
    let full = chat_with(false, id);
    let store = Arc::new(FakeStore::with_chat_and_skills(full.clone(), Vec::new()));
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Chats), cx);
        // Simulate stale turn-start snapshot in UI while store already holds full persisted history.
        v.state.chats = vec![chat_with(true, id)];
        v.state.current = Some(id);
        v.active_turn_chat = Some(id);
        v.dispatch(Message::ReplyStarted, cx);
        v.dispatch(
            Message::ReplyToken {
                delta: "ephemeral partial".to_string(),
            },
            cx,
        );
        v.dispatch(
            Message::Error("engine error: error sending request".to_string()),
            cx,
        );
        assert!(
            v.state.streaming.is_none(),
            "error closes ephemeral streaming buffer"
        );
        assert_eq!(
            v.state.current_chat().map(|c| c.messages().len()),
            Some(1),
            "precondition: UI holds stale 1-message snapshot"
        );
        v.finish_turn_quiesced(0, id, true, cx);
    });
    vtc.run_until_parked();
    draw_now(vtc);
    view.update(vtc, |v, _cx| {
        let msgs = v
            .state
            .current_chat()
            .map(|c| c.messages().to_vec())
            .unwrap_or_default();
        assert_eq!(
            msgs.len(),
            3,
            "after error quiescence UI must reload full persisted messages from store, got {:?}",
            msgs.iter().map(|m| m.content()).collect::<Vec<_>>()
        );
        assert!(msgs
            .iter()
            .any(|m| m.content().contains("Partial answer before drop")));
    });
}

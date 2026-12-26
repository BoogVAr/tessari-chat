//! W2 TDD RED window tests: bottom status/context bar, full width, 12px text and live tree.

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

fn build_chat(n: usize) -> (Chat, Vec<MessageId>) {
    let now = SystemTime::now();
    let id = ChatId::new();
    let mut msgs = Vec::new();
    let mut ids = Vec::new();
    for i in 0..n {
        let mid = MessageId::new();
        ids.push(mid);
        let role = if i % 2 == 0 {
            Role::User
        } else {
            Role::Assistant
        };
        let text = if role == Role::User {
            format!("User message {i} with enough content to measure bubble width")
        } else {
            format!("Assistant plain reply {i} with enough content to measure bubble width")
        };
        msgs.push(ChatMessage::new(mid, id, role, text, now).expect("chat message"));
    }
    (
        Chat::from_parts(id, "W2 chat".to_string(), now, now, msgs, None, None),
        ids,
    )
}

fn open_chat_view(
    cx: &mut TestAppContext,
    chat: Chat,
) -> (gpui::Entity<RootView>, &mut VisualTestContext) {
    let id = chat.id();
    let store = Arc::new(FakeStore::with_chat_and_skills(chat, Vec::new()));
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Chats), cx);
        v.dispatch(Message::SelectChat(id), cx);
        v.state.current = Some(id);
        v.state.engine_label = Some("k3.2-flash".to_string());
        v.dispatch(Message::ContextWindow(Some(1_048_576)), cx);
    });
    vtc.run_until_parked();
    (view, vtc)
}

#[test]
fn w2ux_window_bottom_status_bar_pinned_below_scroll_with_context_meter() {
    let (chat, _) = build_chat(24);
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = open_chat_view(&mut cx, chat);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::ReplyStarted, cx);
        v.dispatch(
            Message::ReplyReasoning {
                delta: "thinking about next step".to_string(),
            },
            cx,
        );
        for i in 0..25 {
            v.dispatch(
                Message::ReplyTool {
                    name: "read".to_string(),
                    target: format!("src/file_{i}.rs"),
                    arguments: format!("{{\"file_path\":\"src/file_{i}.rs\"}}"),
                },
                cx,
            );
        }
    });
    draw_now(vtc);
    let bar1 = vtc
        .debug_bounds("live-turn-status-bar")
        .expect("live-turn-status-bar rendered outside messages scroll");
    let scroll = vtc
        .debug_bounds("messages-scroll")
        .expect("messages-scroll selector present");
    let composer = vtc
        .debug_bounds("composer-card")
        .expect("composer-card present");
    assert!(
        f32::from(bar1.origin.y) >= f32::from(scroll.bottom()) - 1.0,
        "bar must sit at or below scroll bottom: bar_y={:?} scroll_bottom={:?}",
        f32::from(bar1.origin.y),
        f32::from(scroll.bottom())
    );
    assert!(
        f32::from(bar1.bottom()) <= f32::from(composer.origin.y) + 1.0,
        "bar must sit above composer card: bar_bottom={:?} composer_top={:?}",
        f32::from(bar1.bottom()),
        f32::from(composer.origin.y)
    );
    assert!(
        vtc.debug_bounds("live-context-meter").is_some(),
        "context meter visible inside bottom bar on cloud context window"
    );

    let y1 = f32::from(bar1.origin.y);
    view.update(vtc, |v, _cx| {
        let max_off = v.messages_scroll.max_offset().y;
        v.messages_scroll
            .set_offset(gpui::point(gpui::px(0.0), gpui::px(0.0) - max_off));
    });
    draw_now(vtc);
    let bar2 = vtc
        .debug_bounds("live-turn-status-bar")
        .expect("bar still present after scrolling messages");
    let y2 = f32::from(bar2.origin.y);
    assert!(
        (y2 - y1).abs() < 1.0,
        "bottom status bar position must not move with message scroll: y1={y1} y2={y2}"
    );
}

#[test]
fn w2ux_window_messages_full_width_and_body_font_12px() {
    let (chat, ids) = build_chat(2);
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (_view, vtc) = open_chat_view(&mut cx, chat);
    draw_now(vtc);
    let scroll = vtc
        .debug_bounds("messages-scroll")
        .expect("messages-scroll bounds");
    let sw = f32::from(scroll.size.width);
    assert!(sw > 200.0, "message column has real width, got {sw}");
    for (i, mid) in ids.iter().enumerate() {
        let sel: &'static str = Box::leak(format!("msg-bubble-{mid}").into_boxed_str());
        let b = vtc
            .debug_bounds(sel)
            .unwrap_or_else(|| panic!("bubble bounds for message {i} ({mid})"));
        let ratio = f32::from(b.size.width) / sw;
        assert!(
            ratio >= 0.95,
            "message {i} bubble width must be >=95% of message column ({sw}), ratio={ratio:.3}"
        );
    }
    assert_eq!(
        crate::tool_blocks::live::chat_body_font_size_px(),
        12.0,
        "user verbatim choice: body font 12px when current is 14px"
    );
}

#[test]
fn w2ux_window_live_turn_renders_shared_tool_group_tree() {
    let (chat, _) = build_chat(1);
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = open_chat_view(&mut cx, chat);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::ReplyStarted, cx);
        v.dispatch(
            Message::ReplyTool {
                name: "read".to_string(),
                target: "src/lib.rs".to_string(),
                arguments: r#"{"file_path":"src/lib.rs"}"#.to_string(),
            },
            cx,
        );
    });
    draw_now(vtc);
    let (anchors, items_len) = view.read_with(vtc, |v, _| {
        let blocks = crate::tool_blocks::live::build_live_turn_blocks(
            v.state.streaming.as_ref().expect("streaming active"),
        );
        let mut anchors = Vec::new();
        let mut items_len = 0;
        for b in blocks {
            if let crate::tool_blocks::TurnBlock::ToolGroup(g) = b {
                items_len += g.calls.len();
                anchors.push(g.anchor);
            }
        }
        (anchors, items_len)
    });
    assert!(
        !anchors.is_empty() && items_len == 1,
        "one live ToolGroup with 1 call"
    );
    for a in anchors {
        let sel: &'static str = Box::leak(format!("tool-group-{a}").into_boxed_str());
        assert!(
            vtc.debug_bounds(sel).is_some(),
            "live group renders shared tg-<anchor> header selector from render_turn_block"
        );
    }
}

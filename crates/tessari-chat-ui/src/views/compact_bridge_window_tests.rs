//! W7 GPUI window test: `/compact` slash flow completes with streaming state settled.

use gpui::{Focusable, TestAppContext, VisualTestContext};

use super::RootView;
use crate::app_settings::ContextFillAction;
use crate::views::test_store::{sample_chat, sample_skills, FakeStore};

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn slash_compact_completion_keeps_streaming_unstuck_and_sets_context_notice(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_component::init);
    let chat = sample_chat(4);
    let chat_id = chat.id();
    let store = std::sync::Arc::new(FakeStore::with_chat_and_skills(
        chat.clone(),
        sample_skills(),
    ));
    let store_in_view = store.clone();
    let (view, vtc) =
        cx.add_window_view(move |window, cx| RootView::new(store_in_view, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.state.chats = vec![chat];
        v.state.current = Some(chat_id);
        cx.notify();
    });
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(view.read_with(vtc, |v, _| v.state.streaming.is_none()));

    let composer_fh = view.read_with(vtc, |v, cx| v.composer.focus_handle(cx));
    vtc.update(|window, cx| composer_fh.focus(window, cx));
    draw_now(vtc);
    let wh = vtc.update(|window, _cx| window.window_handle());
    vtc.cx.simulate_keystrokes(wh, "/ c o m p");
    draw_now(vtc);
    vtc.cx.simulate_keystrokes(wh, "enter");
    vtc.run_until_parked();
    draw_now(vtc);

    assert_eq!(
        store.compact_calls.lock().map(|c| c.len()).unwrap_or(0),
        1,
        "slash compact must invoke compact_chat once"
    );
    assert!(
        view.read_with(vtc, |v, _| v.state.streaming.is_none()),
        "state.streaming must not be stuck after compact completes"
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.context_notice),
        Some((0, ContextFillAction::CompactHistory)),
        "Ok(true) compact completion must dispatch ContextFill compaction notice"
    );
    assert_eq!(
        view.read_with(vtc, |v, cx| v.composer.read(cx).value().to_string()),
        "",
        "composer cleared after compact command"
    );
}

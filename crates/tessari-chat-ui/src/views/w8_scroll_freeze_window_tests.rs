//! W8 GPUI window tests: chat scroll must not freeze or yank back to bottom during streaming.

use std::sync::Arc;

use gpui::{
    point, px, Entity, Modifiers, PlatformInput, Point, ScrollDelta, ScrollEvent, TestAppContext,
    TouchPhase, VisualTestContext,
};

use super::RootView;
use crate::app::Message;
use crate::views::test_store::{sample_chat, FakeStore};

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn wheel_at(pos: Point<gpui::Pixels>, delta_y: f32) -> PlatformInput {
    PlatformInput::Scroll(ScrollEvent {
        position: pos,
        delta: ScrollDelta::Pixels(point(px(0.0), px(delta_y))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    })
}

fn mount_tall_chat(
    cx: &mut TestAppContext,
    chat: tessari_chat_core::chats::Chat,
) -> (Entity<RootView>, &mut VisualTestContext, Arc<FakeStore>) {
    let chat_id = chat.id();
    let store = Arc::new(FakeStore::with_chat_and_skills(chat, Vec::new()));
    let store_in_view = store.clone();
    let (view, vtc) =
        cx.add_window_view(move |window, cx| RootView::new(store_in_view, window, cx));
    vtc.run_until_parked();
    vtc.simulate_resize(gpui::size(px(1100.0), px(800.0)));
    view.update(vtc, |v, cx| {
        v.state.current = Some(chat_id);
        cx.notify();
    });
    draw_now(vtc);
    draw_now(vtc);
    (view, vtc, store)
}

fn gap_from_bottom(view: &Entity<RootView>, vtc: &mut VisualTestContext) -> f32 {
    view.read_with(vtc, |v, _| {
        let g = (v.messages_scroll.max_offset().y + v.messages_scroll.offset().y).max(px(0.0));
        f32::from(g)
    })
}

fn scroll_center(vtc: &mut VisualTestContext) -> Point<gpui::Pixels> {
    let b = vtc
        .debug_bounds("messages-scroll")
        .unwrap_or_else(|| panic!("messages-scroll bounds missing"));
    point(
        b.origin.x + b.size.width / 2.0,
        b.origin.y + b.size.height / 2.0,
    )
}

#[gpui::test]
fn w8_slow_wheel_up_ticks_during_stream_are_not_snapped_back(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (view, vtc, _store) = mount_tall_chat(cx, sample_chat(40));
    view.update(vtc, |v, cx| v.jump_to_bottom(cx));
    draw_now(vtc);
    draw_now(vtc);

    let max0 = view.read_with(vtc, |v, _| v.messages_scroll.max_offset().y);
    assert!(
        max0 > px(100.0),
        "control: chat content must be scrollable (max_offset={max0:?})"
    );

    view.update(vtc, |v, cx| v.dispatch(Message::ReplyStarted, cx));
    draw_now(vtc);
    let pos = scroll_center(vtc);

    let mut trace: Vec<(f32, f32, bool)> = Vec::new();
    for tick in 0..4 {
        // User issues a gentle 10px wheel-up tick (typical trackpad/slow wheel step).
        vtc.update(|window, cx| {
            window.dispatch_event(wheel_at(pos, 10.0), cx);
        });
        vtc.run_until_parked();
        draw_now(vtc);
        let gap_after_wheel = gap_from_bottom(&view, vtc);

        // Between user input ticks a token batch arrives and triggers render.
        view.update(vtc, |v, cx| {
            v.dispatch(
                Message::ReplyToken {
                    delta: format!("stream token batch {tick} adding more live reply lines\n\n"),
                },
                cx,
            );
        });
        vtc.run_until_parked();
        draw_now(vtc);
        let gap_after_stream = gap_from_bottom(&view, vtc);
        let stick = view.read_with(vtc, |v, _| v.stick_to_bottom);
        trace.push((gap_after_wheel, gap_after_stream, stick));
    }

    let final_gap = gap_from_bottom(&view, vtc);
    let final_stick = view.read_with(vtc, |v, _| v.stick_to_bottom);
    assert!(
        !final_stick && final_gap >= 25.0,
        "40px of upward wheel intent in 10px ticks during streaming must move user away from bottom and stay unpinned (gap={final_gap:.2}, stick={final_stick}); per-tick (after_wheel, after_stream, stick) = {trace:?}"
    );
}

#[gpui::test]
fn w8_returning_to_bottom_repins_auto_follow(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (view, vtc, _store) = mount_tall_chat(cx, sample_chat(40));
    view.update(vtc, |v, cx| v.jump_to_bottom(cx));
    draw_now(vtc);
    draw_now(vtc);
    let pos = scroll_center(vtc);

    // Hard wheel up unpins.
    vtc.update(|window, cx| {
        window.dispatch_event(wheel_at(pos, 200.0), cx);
    });
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(!view.read_with(vtc, |v, _| v.stick_to_bottom));

    // Scrolling back down toward bottom re-pins follow within threshold.
    for _ in 0..12 {
        vtc.update(|window, cx| {
            window.dispatch_event(wheel_at(pos, -80.0), cx);
        });
        vtc.run_until_parked();
        draw_now(vtc);
        if view.read_with(vtc, |v, _| v.stick_to_bottom) {
            break;
        }
    }
    assert!(
        view.read_with(vtc, |v, _| v.stick_to_bottom),
        "scrolling back down to bottom must re-enable stick_to_bottom (control)"
    );
    assert!(gap_from_bottom(&view, vtc) <= 24.0);
}

#[gpui::test]
fn w8_unpinned_offset_survives_subsequent_token_renders(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (view, vtc, _store) = mount_tall_chat(cx, sample_chat(40));
    view.update(vtc, |v, cx| v.jump_to_bottom(cx));
    draw_now(vtc);
    draw_now(vtc);

    view.update(vtc, |v, cx| v.dispatch(Message::ReplyStarted, cx));
    draw_now(vtc);
    let pos = scroll_center(vtc);

    vtc.update(|window, cx| {
        window.dispatch_event(wheel_at(pos, 10.0), cx);
    });
    vtc.run_until_parked();
    draw_now(vtc);

    let off_unpin = view.read_with(vtc, |v, _| v.messages_scroll.offset().y);
    assert!(
        !view.read_with(vtc, |v, _| v.stick_to_bottom),
        "10px upward tick must unpin follow immediately"
    );

    for i in 0..6 {
        view.update(vtc, |v, cx| {
            v.dispatch(
                Message::ReplyToken {
                    delta: format!("more streamed tokens after user unpinned {i}\n\n"),
                },
                cx,
            );
        });
        vtc.run_until_parked();
        draw_now(vtc);
    }
    let off_after = view.read_with(vtc, |v, _| v.messages_scroll.offset().y);
    assert!(
        !view.read_with(vtc, |v, _| v.stick_to_bottom),
        "stick_to_bottom stays false while unpinned stream renders arrive"
    );
    let delta_off = f32::from(off_after - off_unpin).abs();
    assert!(
        delta_off < 0.5,
        "token renders must not move unpinned scroll offset back toward bottom (moved {delta_off}px from {off_unpin:?} to {off_after:?})"
    );
}

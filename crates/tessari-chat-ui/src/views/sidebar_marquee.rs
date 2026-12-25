//! GPUI glue for sidebar chat row hover marquee and timer scheduling.

use std::time::Duration;

use gpui::Context;
use tessari_chat_types::ChatId;

use crate::sidebar_marquee::{estimated_overflow_px, MARQUEE_TICK_DURATION_MS, MARQUEE_TICK_MS};

use super::RootView;

/// Estimated available width in pixels of the chat title slot in the 260px sidebar.
pub(crate) const DEFAULT_TITLE_SLOT_WIDTH_PX: f32 = 120.0;

/// Applies row hover transition on the view state and schedules timer ticks when active.
pub(crate) fn row_hover_changed(
    view: &mut RootView,
    chat_id: ChatId,
    hovered: bool,
    cx: &mut Context<RootView>,
) {
    if hovered {
        let title = view
            .state
            .chats
            .iter()
            .find(|chat| chat.id() == chat_id)
            .map(|chat| chat.title().to_string())
            .unwrap_or_default();
        let overflow = estimated_overflow_px(&title, DEFAULT_TITLE_SLOT_WIDTH_PX);
        let gen = view.sidebar_marquee.enter(chat_id, overflow);
        if !view.sidebar_marquee.timer_settled() {
            spawn_marquee_timer(gen, cx);
        }
    } else {
        view.sidebar_marquee.leave(chat_id);
    }
    cx.notify();
}

/// Returns the current horizontal offset to apply to `chat_id` title inner text.
pub(crate) fn title_offset_for(view: &RootView, chat_id: ChatId) -> f32 {
    if view.sidebar_marquee.hovered() == Some(chat_id) {
        view.sidebar_marquee.offset_px()
    } else {
        0.0
    }
}

fn spawn_marquee_timer(gen: u64, cx: &mut Context<RootView>) {
    cx.spawn(async move |this, cx| loop {
        cx.background_executor()
            .timer(Duration::from_millis(MARQUEE_TICK_DURATION_MS))
            .await;
        let keep_running = this
            .update(&mut *cx, |view, cx| {
                if view.sidebar_marquee.generation() != gen
                    || view.sidebar_marquee.hovered().is_none()
                {
                    return false;
                }
                let overflow = view.sidebar_marquee.overflow_px();
                view.sidebar_marquee.tick(MARQUEE_TICK_MS, overflow);
                cx.notify();
                !view.sidebar_marquee.timer_settled()
            })
            .unwrap_or(false);
        if !keep_running {
            break;
        }
    })
    .detach();
}

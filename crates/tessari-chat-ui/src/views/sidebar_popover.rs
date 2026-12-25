//! Overlay view builder for the adjacent sidebar chat hover popover.

use std::time::SystemTime;

use gpui::{
    div, point, px, AnyElement, AvailableSpace, Context, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Role, StatefulInteractiveElement, Styled,
};
use gpui_component::v_flex;
use tessari_chat_types::ChatId;

use super::RootView;
use crate::sidebar_popover::{popover_content, POPOVER_GAP_PX, POPOVER_MAX_WIDTH_PX};
use crate::theme::Theme;

/// Returns popover overlay element for `chat_id` when hover intent is active.
pub(super) fn row_popover_element(
    this: &RootView,
    chat_id: ChatId,
    theme: &Theme,
    _cx: &mut Context<RootView>,
) -> Option<AnyElement> {
    if !this.sidebar_marquee.popover_visible() || this.sidebar_marquee.hovered() != Some(chat_id) {
        return None;
    }
    let chat = this
        .state
        .chats
        .iter()
        .find(|chat| chat.id() == chat_id)
        .cloned()?;
    let content = popover_content(&chat, &this.state.projects, SystemTime::now());
    let t = theme.colors;
    let title_for_aria = content.title.clone();

    let card = v_flex()
        .id("chat-hover-popover")
        .debug_selector(|| "chat-hover-popover".to_string())
        .role(Role::Tooltip)
        .aria_label(format!("Chat details: {title_for_aria}"))
        .max_w(px(POPOVER_MAX_WIDTH_PX))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_2()
        .gap(px(theme.space_1))
        .child(
            div()
                .w_full()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_weight(FontWeight::BOLD)
                .text_sm()
                .text_color(t.text_primary)
                .debug_selector(|| "chat-hover-popover-title".to_string())
                .child(content.title.clone()),
        )
        .children(
            content
                .context_lines
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    div()
                        .w_full()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .debug_selector(move || format!("chat-hover-popover-ctx-{index}"))
                        .child(line.clone())
                        .into_any_element()
                }),
        );

    let card_any = card.into_any_element();
    Some(
        gpui::canvas(
            move |item, window, cx| {
                let mut pop = gpui::deferred(
                    gpui::anchored()
                        .attach(item, gpui::Anchor::TopRight)
                        .anchor(gpui::Anchor::TopLeft)
                        .offset(point(px(POPOVER_GAP_PX), px(0.0)))
                        .child(card_any),
                )
                .into_any_element();
                pop.prepaint_as_root(item.origin, AvailableSpace::min_size(), window, cx);
                pop
            },
            |_, mut pop, window, cx| pop.paint(window, cx),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

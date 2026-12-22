//! Sidebar: brand, navigation, chat list.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex};

use crate::app::Message;
use crate::theme::Theme;

use super::RootView;

pub(super) fn sidebar(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let current = this.state.current_chat().cloned();
    v_flex()
        .w(px(260.0))
        .h_full()
        .bg(t.surface_raised)
        .border_r_1()
        .border_color(t.border)
        .p_4()
        .gap(px(theme.space_3))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(theme.space_2))
                        .child(
                            gpui::svg()
                                .data(include_bytes!("../../assets/logo-mark-light.svg"))
                                .size(px(22.0)),
                        )
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_primary)
                                .child("tessari"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(tessari_chat_constants::APP_VERSION),
                ),
        )
        .child(
            v_flex()
                .gap(px(theme.space_1))
                .child(nav_entry(
                    this,
                    "nav-chats",
                    "Chats",
                    crate::app::NavSection::Chats,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-models",
                    "Models",
                    crate::app::NavSection::Models,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-monitor",
                    "Monitor",
                    crate::app::NavSection::Monitor,
                    theme,
                    cx,
                )),
        )
        .child(
            Button::new("new-chat")
                .primary()
                .label("New chat")
                .w_full()
                .on_click(cx.listener(|this, event, window, cx| this.new_chat(event, window, cx))),
        )
        .child(div().text_xs().text_color(t.text_secondary).child("CHATS"))
        .child(
            v_flex().gap(px(theme.space_1)).children(
                this.state
                    .visible_chats()
                    .map(|chat| {
                        let selected = current.as_ref().is_some_and(|c| c.id() == chat.id());
                        let id = chat.id();
                        let delete_id = chat.id();
                        h_flex()
                            .id(SharedString::from(format!("chat-{}", chat.id())))
                            .role(Role::Button)
                            .rounded(px(theme.radius_interactive))
                            .px_3()
                            .py_2()
                            .cursor_pointer()
                            .bg(if selected {
                                t.surface_hover
                            } else {
                                gpui::transparent_black()
                            })
                            .items_center()
                            .gap(px(theme.space_2))
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(t.text_primary)
                                    .text_sm()
                                    .child(chat.title().to_string()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("chat-del-{}", chat.id())))
                                    .role(Role::Button)
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(t.text_secondary)
                                    .child("✕")
                                    .on_click(cx.listener(move |this, _event, _window, cx| {
                                        super::RootView::delete_chat(this, delete_id, cx);
                                    })),
                            )
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                this.dispatch(Message::SelectChat(id), cx);
                            }))
                    })
                    .collect::<Vec<_>>(),
            ),
        )
        .child(loaded_model_block(this, theme))
}

/// One sidebar menu entry (Chats / Models / Monitor) — a row, not a tab.
fn nav_entry(
    this: &RootView,
    id: &'static str,
    label: &'static str,
    section: crate::app::NavSection,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let selected = this.state.nav == section;
    div()
        .id(id)
        .role(Role::Button)
        .rounded(px(theme.radius_interactive))
        .px_3()
        .py_2()
        .cursor_pointer()
        .text_sm()
        .bg(if selected {
            t.surface_hover
        } else {
            gpui::transparent_black()
        })
        .text_color(t.text_primary)
        .child(label)
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.dispatch(Message::Nav(section), cx);
        }))
}

/// Bottom-left card: the active model and its key parameters.
fn loaded_model_block(this: &RootView, theme: &Theme) -> impl IntoElement {
    let t = theme.colors;
    let loaded = this.state.engine_label.is_some();
    let label = this
        .state
        .engine_label
        .clone()
        .unwrap_or_else(|| "No model loaded".to_string());
    let status = if this.state.streaming.is_some() {
        "Generating a reply"
    } else if loaded {
        "Idle"
    } else {
        "Load a model to start"
    };
    let mut block = v_flex()
        .gap(px(2.0))
        .rounded(px(theme.radius_card))
        .bg(t.surface_hover)
        .p_3()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_primary)
                .child(label),
        )
        .child(div().text_xs().text_color(t.text_secondary).child(status));
    if let Some(window) = this.state.context_window.filter(|window| *window > 0) {
        block = block.child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child(format!("{} context", super::stats::format_count(window))),
        );
    }
    block
}

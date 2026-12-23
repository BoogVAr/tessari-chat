//! Sidebar: brand, navigation, chat list.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled,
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
                                .child(tessari_chat_constants::APP_NAME),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(tessari_chat_constants::APP_VERSION),
                ),
        )
        // New chat sits above the chat list.
        .child(
            Button::new("new-chat")
                .primary()
                .child(super::icon_lead("\u{ff0b}", "New chat"))
                .w_full()
                .on_click(cx.listener(|this, event, window, cx| this.new_chat(event, window, cx))),
        )
        // Chats scroll when there are many.
        .child(
            div()
                .id("chat-list-scroll")
                .flex_1()
                .min_h(px(64.0))
                .overflow_y_scroll()
                .child(super::chat_tree::chat_tree(this, theme, cx)),
        )
        // Everything else (navigation, active model) sits below.
        .child(
            v_flex()
                .gap(px(theme.space_1))
                .child(nav_entry(
                    this,
                    "nav-chats",
                    "\u{25a4}",
                    "Chats",
                    crate::app::NavSection::Chats,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-library",
                    "\u{2b21}",
                    "Library",
                    crate::app::NavSection::Library,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-search",
                    "\u{2315}",
                    "Model Search",
                    crate::app::NavSection::ModelSearch,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-engines",
                    "\u{25a3}",
                    "Engines",
                    crate::app::NavSection::Engines,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-skills",
                    "\u{2692}",
                    "Skills",
                    crate::app::NavSection::Skills,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-settings",
                    "\u{2699}",
                    "Settings",
                    crate::app::NavSection::Settings,
                    theme,
                    cx,
                ))
                .child(nav_entry(
                    this,
                    "nav-monitor",
                    "\u{25f7}",
                    "Monitor",
                    crate::app::NavSection::Monitor,
                    theme,
                    cx,
                )),
        )
        .child(loaded_model_block(this, theme, cx))
}

/// One sidebar menu entry (Chats / Models / Monitor) — a row, not a tab.
fn nav_entry(
    this: &RootView,
    id: &'static str,
    icon: &'static str,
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
        .child(
            h_flex()
                .gap(px(theme.space_2))
                .items_center()
                .child(
                    div()
                        .text_xl()
                        .flex_none()
                        .text_color(t.text_secondary)
                        .child(icon),
                )
                .child(label),
        )
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.dispatch(Message::Nav(section), cx);
        }))
}

/// Bottom-left card: the active model and its key parameters. Clicking it
/// opens the model page (load/unload, selection, context).
fn loaded_model_block(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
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
        .id("loaded-model-block")
        .role(Role::Button)
        .cursor_pointer()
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
    block.on_click(cx.listener(|this, _event, _window, cx| {
        this.dispatch(Message::Nav(crate::app::NavSection::ActiveModel), cx);
    }))
}

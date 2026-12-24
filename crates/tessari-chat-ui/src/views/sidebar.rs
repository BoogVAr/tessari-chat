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
        // Bottom navigation bar + active model card (active model stays last).
        .child(bottom_nav_bar(this, theme, cx))
        .child(loaded_model_block(this, theme, cx))
}

fn bottom_nav_bar(this: &RootView, theme: &Theme, cx: &mut Context<RootView>) -> impl IntoElement {
    let mut bar = h_flex().w_full().gap(px(theme.space_1));
    for (section, label, icon) in crate::app::sidebar_primary_nav() {
        bar = bar.child(nav_cell(this, label, icon, label, section, theme, cx));
    }
    let more_active = this.state.sidebar_more_open
        || crate::app::sidebar_more_nav()
            .iter()
            .any(|(section, _, _)| *section == this.state.nav);
    bar = bar.child(more_cell(this, more_active, theme, cx));

    let wrapper = div()
        .relative()
        .w_full()
        .child(bar)
        .on_mouse_down_out(cx.listener(|this, _event, _window, cx| {
            if this.state.sidebar_more_open {
                this.dispatch(Message::CloseSidebarMore, cx);
            }
        }));
    if this.state.sidebar_more_open {
        wrapper.child(more_popup(theme, cx)).into_any_element()
    } else {
        wrapper.into_any_element()
    }
}

fn nav_cell(
    _this: &RootView,
    label: &'static str,
    icon: &'static str,
    id_prefix: &'static str,
    section: crate::app::NavSection,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let selected = _this.state.nav == section;
    div()
        .id(gpui::SharedString::from(format!("bottom-nav-{id_prefix}")))
        .role(Role::Button)
        .aria_label(label)
        .flex_1()
        .min_w(px(0.0))
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .py_1p5()
        .bg(if selected {
            t.surface_hover
        } else {
            gpui::transparent_black()
        })
        .child(
            v_flex()
                .items_center()
                .justify_center()
                .gap(px(1.0))
                .child(
                    div()
                        .text_base()
                        .text_color(if selected { t.accent } else { t.text_secondary })
                        .child(icon),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(if selected {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(t.text_primary)
                        .child(label),
                ),
        )
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.dispatch(Message::Nav(section), cx);
        }))
        .into_any_element()
}

fn more_cell(
    _this: &RootView,
    active: bool,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    div()
        .id("bottom-nav-more")
        .role(Role::Button)
        .aria_label("More")
        .flex_1()
        .min_w(px(0.0))
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .py_1p5()
        .bg(if active {
            t.surface_hover
        } else {
            gpui::transparent_black()
        })
        .child(
            v_flex()
                .items_center()
                .justify_center()
                .gap(px(1.0))
                .child(
                    div()
                        .text_base()
                        .text_color(if active { t.accent } else { t.text_secondary })
                        .child("\u{22ef}"),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(t.text_primary)
                        .child("More"),
                ),
        )
        .on_click(cx.listener(|this, _event, _window, cx| {
            this.dispatch(Message::ToggleSidebarMore, cx);
        }))
        .into_any_element()
}

fn more_popup(theme: &Theme, cx: &mut Context<RootView>) -> impl IntoElement {
    let t = theme.colors;
    let mut menu = v_flex()
        .id("sidebar-more-menu")
        .role(Role::Menu)
        .aria_label("More navigation")
        .absolute()
        .bottom(px(58.0))
        .left(px(0.0))
        .w_full()
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_1()
        .gap(px(2.0));
    for (section, label, icon) in crate::app::sidebar_more_nav() {
        menu = menu.child(
            div()
                .id(gpui::SharedString::from(format!("more-item-{label}")))
                .role(Role::MenuItem)
                .aria_label(label)
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_3()
                .py_2()
                .text_sm()
                .text_color(t.text_primary)
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(theme.space_2))
                        .child(div().text_color(t.text_secondary).child(icon))
                        .child(label),
                )
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.dispatch(Message::Nav(section), cx);
                })),
        );
    }
    menu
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

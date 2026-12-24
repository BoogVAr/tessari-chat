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
    let mut col = v_flex().w_full().gap(px(theme.space_1));
    for (section, label, icon) in crate::app::sidebar_primary_nav() {
        col = col.child(vertical_nav_row(this, label, icon, section, theme, cx));
    }
    col = col.child(more_block(this, theme, cx));
    col
}

fn vertical_nav_row(
    this: &RootView,
    label: &'static str,
    icon: &'static str,
    section: crate::app::NavSection,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let selected = this.state.nav == section;
    div()
        .id(gpui::SharedString::from(format!("bottom-nav-{label}")))
        .role(Role::Button)
        .aria_label(label)
        .w_full()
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
                .items_center()
                .gap(px(theme.space_2))
                .child(
                    div()
                        .text_xl()
                        .w(px(20.0))
                        .flex_none()
                        .text_color(if selected { t.accent } else { t.text_secondary })
                        .child(icon),
                )
                .child(label),
        )
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.dispatch(Message::Nav(section), cx);
        }))
        .into_any_element()
}

fn more_block(this: &RootView, theme: &Theme, cx: &mut Context<RootView>) -> gpui::AnyElement {
    let t = theme.colors;
    let active = this.state.sidebar_more_open
        || crate::app::sidebar_more_nav()
            .iter()
            .any(|(section, _, _)| *section == this.state.nav);
    let row = div()
        .id("bottom-nav-more")
        .role(Role::Button)
        .aria_label("More")
        .w_full()
        .rounded(px(theme.radius_interactive))
        .px_3()
        .py_2()
        .cursor_pointer()
        .text_sm()
        .bg(if active {
            t.surface_hover
        } else {
            gpui::transparent_black()
        })
        .text_color(t.text_primary)
        .child(
            h_flex()
                .items_center()
                .gap(px(theme.space_2))
                .child(
                    div()
                        .text_xl()
                        .w(px(20.0))
                        .flex_none()
                        .text_color(if active { t.accent } else { t.text_secondary })
                        .child("\u{22ef}"),
                )
                .child(div().flex_1().child("More"))
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child("\u{25b8}"),
                ),
        )
        .on_click(cx.listener(|this, _event, _window, cx| {
            this.dispatch(Message::ToggleSidebarMore, cx);
        }));

    let mut holder = div().relative().w_full().child(row);
    if this.state.sidebar_more_open {
        holder = holder.child(flyout_canvas(this, theme, cx));
    }
    holder.into_any_element()
}

fn flyout_canvas(this: &RootView, theme: &Theme, cx: &mut Context<RootView>) -> gpui::AnyElement {
    use gpui::{point, px as gp_px, Anchor, AvailableSpace, Edges};
    let t = theme.colors;
    let mut menu_card = v_flex()
        .id("sidebar-more-menu")
        .role(Role::Menu)
        .aria_label("More navigation")
        .w(px(188.0))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_1()
        .gap(px(2.0))
        .on_mouse_down_out(cx.listener(|this, _event, _window, cx| {
            if this.state.sidebar_more_open {
                this.dispatch(Message::CloseSidebarMore, cx);
            }
        }));
    for (section, label, icon) in crate::app::sidebar_more_nav() {
        menu_card = menu_card.child(
            div()
                .id(gpui::SharedString::from(format!("more-item-{label}")))
                .role(Role::MenuItem)
                .aria_label(label)
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_3()
                .py_2()
                .text_sm()
                .bg(if this.state.nav == section {
                    t.surface_hover
                } else {
                    gpui::transparent_black()
                })
                .text_color(t.text_primary)
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(theme.space_2))
                        .child(div().text_base().text_color(t.text_secondary).child(icon))
                        .child(label),
                )
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        this.dispatch(Message::Nav(section), cx);
                    }),
                ),
        );
    }
    let card_any = menu_card.into_any_element();

    gpui::canvas(
        move |item, window, cx| {
            let mut submenu = gpui::deferred(
                gpui::anchored()
                    .attach(
                        item.extend(Edges {
                            top: gp_px(2.0),
                            bottom: gp_px(2.0),
                            left: gp_px(6.0),
                            right: gp_px(6.0),
                        }),
                        Anchor::TopRight,
                    )
                    .anchor(Anchor::TopLeft)
                    .offset(point(gp_px(4.0), gp_px(0.0)))
                    .snap_to_window_with_margin(gp_px(8.0))
                    .child(card_any),
            )
            .into_any_element();
            submenu.prepaint_as_root(item.origin, AvailableSpace::min_size(), window, cx);
            submenu
        },
        |_, mut submenu, window, cx| submenu.paint(window, cx),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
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

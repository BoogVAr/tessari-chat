//! Configuration and interim Agents & tools tabs (catalog completed in S3).

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled,
};
use gpui_component::{h_flex, v_flex};

use crate::server_state::ServerDraftField;
use crate::theme::Theme;

use super::server_view::{caption, card, card_title, input_box, switch_row, text_button};
use super::RootView;

pub(super) fn config_tab(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let server_state = &this.state.server;

    let port_and_prefix = h_flex()
        .w_full()
        .gap(px(theme.space_4))
        .child(
            v_flex()
                .flex_1()
                .gap(px(theme.space_1))
                .child(div().text_sm().text_color(t.text_primary).child("Port"))
                .child(input_box(&this.server_port_input, theme)),
        )
        .child(
            v_flex()
                .flex_1()
                .gap(px(theme.space_1))
                .child(
                    div()
                        .text_sm()
                        .text_color(t.text_primary)
                        .child("API prefix"),
                )
                .child(input_box(&this.server_prefix_input, theme)),
        );

    let key_row = v_flex()
        .gap(px(theme.space_1))
        .child(div().text_sm().text_color(t.text_primary).child("API key"))
        .child(
            h_flex()
                .items_center()
                .gap(px(theme.space_2))
                .child(
                    div()
                        .flex_1()
                        .child(input_box(&this.server_key_input, theme)),
                )
                .child(
                    text_button("server-generate-key", "Generate key", false, theme).on_click(
                        cx.listener(|this, _e, _w, cx| {
                            let key = format!(
                                "tessari_{}",
                                tessari_chat_types::ChatId::new()
                                    .to_string()
                                    .replace('-', "")
                            );
                            this.dispatch(
                                crate::app::Message::ServerDraftChanged(
                                    ServerDraftField::ApiKey,
                                    key,
                                ),
                                cx,
                            );
                        }),
                    ),
                ),
        );

    let mut card_el = card(theme, "server-config-card")
        .child(card_title("Server configuration", theme))
        .child(caption(
            format!(
                "Server host: {}",
                if server_state.draft_share_lan {
                    "0.0.0.0 \u{00b7} Local network"
                } else {
                    "127.0.0.1 \u{00b7} This device only"
                }
            ),
            theme,
        ))
        .child(port_and_prefix)
        .child(key_row)
        .child(switch_row(
            "Share on local network",
            "Allow other devices on your network to connect (requires API key)",
            server_state.draft_share_lan,
            "server-cfg-lan-switch",
            "lan",
            theme,
            cx,
        ))
        .child(switch_row(
            "Start automatically",
            "Start the server when Tessari Chat opens",
            server_state.draft_auto_start,
            "server-autostart-switch",
            "autostart",
            theme,
            cx,
        ));

    let mut advanced = v_flex().gap(px(theme.space_2)).w_full();
    advanced = advanced.child(
        div()
            .id("server-advanced-toggle")
            .role(Role::Button)
            .aria_label("Advanced settings")
            .cursor_pointer()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.accent)
            .child(if server_state.advanced_open {
                "Advanced settings (expanded)"
            } else {
                "Advanced settings"
            })
            .on_click(cx.listener(|this, _e, _w, cx| {
                this.dispatch(crate::app::Message::ToggleServerAdvanced, cx);
            })),
    );
    if server_state.advanced_open {
        advanced = advanced
            .child(
                v_flex()
                    .gap(px(theme.space_1))
                    .child(caption(
                        "CORS allow origin (browser origin or empty for loopback origins)",
                        theme,
                    ))
                    .child(input_box(&this.server_cors_input, theme)),
            )
            .child(caption(
                format!(
                    "Rate limit: {} req/min \u{00b7} Max in-flight: {}",
                    server_state.snapshot.settings.rate_limit_per_min,
                    server_state.snapshot.settings.max_in_flight
                ),
                theme,
            ));
    }
    card_el = card_el.child(advanced);

    card_el = card_el.child(
        h_flex()
            .items_center()
            .gap(px(theme.space_3))
            .child(
                text_button("server-save-config-btn", "Save settings", true, theme).on_click(
                    cx.listener(|this, _e, _w, cx| {
                        super::server_actions::save_server_config(this, cx);
                    }),
                ),
            )
            .child(caption(
                "Changes to port or host apply to the running listener automatically when saved.",
                theme,
            )),
    );

    div()
        .id("server-config-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px_6()
        .pb_6()
        .child(card_el)
}

pub(super) fn agents_tools_tab(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    card(theme, "server-agents-card")
        .child(card_title("Agents & tools", theme))
        .child(caption("Find a tool...", theme))
        .child(input_box(&this.server_tool_search_input, theme))
        .child(caption(
            "One-click Claude Code and Codex CLI connectors and manual setup guides are wired in the integrations slice. You can connect any OpenAI- or Anthropic-compatible client right now with Connect an app.",
            theme,
        ))
        .child(
            text_button("server-agents-connect-btn", "Connect an app", true, theme)
                .on_click(cx.listener(|this, _e, _w, cx| {
                    this.dispatch(crate::app::Message::SetServerConnectModal(true), cx);
                })),
        )
}

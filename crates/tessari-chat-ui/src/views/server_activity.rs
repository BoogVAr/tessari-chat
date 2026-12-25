//! Activity tab: 6 stat cards, filters, search and master-detail request inspector.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::{h_flex, v_flex};

use crate::server_state::{ActivityFilter, ActivityRowStatus, RequestRowData};
use crate::theme::Theme;

use super::server_view::{caption, card, card_title, input_box, text_button};
use super::RootView;

pub(super) fn activity_tab(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let stats = this.state.server.snapshot.stats;

    let filters = h_flex()
        .w_full()
        .items_center()
        .gap(px(theme.space_2))
        .children(ActivityFilter::all().into_iter().map(|f| {
            let selected = this.state.server.filter == f;
            div()
                .id(SharedString::from(format!("server-filter-{}", f.label())))
                .role(Role::Button)
                .aria_label(f.label())
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_2p5()
                .py_1()
                .text_xs()
                .font_weight(if selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(if selected {
                    t.surface_hover
                } else {
                    t.surface_base
                })
                .text_color(if selected { t.accent } else { t.text_primary })
                .child(f.label())
                .on_click(cx.listener(move |this, _e, _w, cx| {
                    this.dispatch(crate::app::Message::ServerFilterChanged(f), cx);
                }))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl_2()
                .child(input_box(&this.server_search_input, theme)),
        );

    let filtered = this.state.server.filtered_rows();
    let mut list = v_flex()
        .id("server-activity-list")
        .w(px(300.0))
        .flex_none()
        .h_full()
        .overflow_y_scroll()
        .gap(px(theme.space_1));

    if filtered.is_empty() {
        let empty_msg = if this.state.server.snapshot.rows.is_empty() {
            "No API traffic yet \u{00b7} send a request to see it here"
        } else {
            "No requests match this filter"
        };
        list = list.child(
            div()
                .id("server-activity-empty")
                .p_3()
                .child(caption(empty_msg, theme)),
        );
    } else {
        for r in filtered {
            let selected = this.state.server.effective_selected_seq() == Some(r.seq);
            let meta = format!(
                "{} \u{00b7} {} \u{00b7} {} ms",
                r.status.label(),
                r.endpoint,
                r.latency_ms
            );
            let aria = format!("Request {} {} {}", r.seq, r.status.label(), r.model);
            let row_seq = r.seq;
            list = list.child(
                div()
                    .id(SharedString::from(format!("server-req-{}", r.seq)))
                    .role(Role::Button)
                    .aria_label(aria)
                    .cursor_pointer()
                    .w_full()
                    .rounded(px(theme.radius_interactive))
                    .border_1()
                    .border_color(if selected { t.accent } else { t.border })
                    .bg(if selected {
                        t.surface_hover
                    } else {
                        t.surface_raised
                    })
                    .p_2()
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.text_primary)
                                            .child(format!("#{} {}", r.seq, r.model)),
                                    )
                                    .child(status_chip(r.status, theme)),
                            )
                            .child(caption(meta, theme)),
                    )
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.dispatch(crate::app::Message::SelectServerRequest(row_seq), cx);
                    })),
            );
        }
    }

    let detail = detail_pane(this.state.server.selected_record(), theme);

    v_flex()
        .debug_selector(|| "server-activity-content".to_string())
        .flex_1()
        .min_h_0()
        .w_full()
        .px_6()
        .pb_6()
        .gap(px(theme.space_3))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(caption(
                    "Requests to this server while Tessari Chat is open.",
                    theme,
                ))
                .child(
                    h_flex()
                        .gap(px(theme.space_2))
                        .child(
                            text_button("server-refresh-btn", "Refresh", false, theme).on_click(
                                cx.listener(|this, _e, _w, cx| {
                                    super::server_actions::refresh_server_now(this, cx);
                                }),
                            ),
                        )
                        .child(
                            text_button("server-clear-log-btn", "Clear log", false, theme)
                                .on_click(cx.listener(|this, _e, _w, cx| {
                                    super::server_actions::clear_server_activity(this, cx);
                                })),
                        ),
                ),
        )
        .child(h_flex().w_full().gap(px(theme.space_2)).children([
            stat_card("IN FLIGHT", stats.in_flight.to_string(), theme),
            stat_card("REQUESTS", stats.requests.to_string(), theme),
            stat_card("COMPLETED", stats.completed.to_string(), theme),
            stat_card("ERRORS", stats.errors.to_string(), theme),
            stat_card("AVG LATENCY", format_latency(stats.avg_latency_ms), theme),
            stat_card(
                "THROUGHPUT",
                format!("{:.1} tok/s", stats.throughput_tps),
                theme,
            ),
        ]))
        .child(filters)
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap(px(theme.space_3))
                .child(list)
                .child(detail),
        )
}

fn status_chip(status: ActivityRowStatus, theme: &Theme) -> gpui::Div {
    let color = match status {
        ActivityRowStatus::Active => theme.colors.accent,
        ActivityRowStatus::Done => theme.colors.success,
        ActivityRowStatus::Error => theme.colors.error,
    };
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(status.label())
}

fn stat_card(label: &'static str, value: String, theme: &Theme) -> gpui::AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(theme.space_1))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(theme.colors.border)
        .bg(theme.colors.surface_raised)
        .p_3()
        .child(caption(label, theme))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.text_primary)
                .child(value),
        )
        .into_any_element()
}

fn format_latency(ms: f64) -> String {
    if ms >= 1000.0 {
        format!("{:.2} s", ms / 1000.0)
    } else {
        format!("{:.0} ms", ms)
    }
}

fn detail_pane(row: Option<&RequestRowData>, theme: &Theme) -> gpui::AnyElement {
    let t = theme.colors;
    let mut pane = card(theme, "server-request-detail")
        .flex_1()
        .min_w_0()
        .child(card_title("Request inspector", theme));

    let Some(r) = row else {
        return pane
            .child(caption(
                "Select a request to inspect its prompt, reply, tokens and errors.",
                theme,
            ))
            .into_any_element();
    };

    pane = pane
        .child(caption(
            format!(
                "#{} {} \u{00b7} {} \u{00b7} {} \u{00b7} client {}",
                r.seq,
                r.endpoint,
                r.status.label(),
                r.model,
                r.client
            ),
            theme,
        ))
        .child(caption(
            format!(
                "Tokens: {} prompt / {} completion \u{00b7} Latency: {} ms \u{00b7} TTFT: {}",
                r.prompt_tokens,
                r.completion_tokens,
                r.latency_ms,
                r.ttft_ms
                    .map(|v| format!("{v} ms"))
                    .unwrap_or_else(|| "n/a".to_string())
            ),
            theme,
        ));

    if let Some(err) = &r.error {
        pane = pane.child(
            div()
                .text_xs()
                .text_color(t.error)
                .child(format!("Error: {err}")),
        );
    }

    pane = pane
        .child(
            v_flex().gap(px(2.0)).child(caption("Prompt", theme)).child(
                div()
                    .text_sm()
                    .text_color(t.text_primary)
                    .child(r.prompt_preview.clone()),
            ),
        )
        .child(
            v_flex().gap(px(2.0)).child(caption("Reply", theme)).child(
                div()
                    .text_sm()
                    .text_color(t.text_primary)
                    .child(r.reply_preview.clone()),
            ),
        );

    pane.into_any_element()
}

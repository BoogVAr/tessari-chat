//! Launch `Cloud provider` tab and shared segmented tab strip.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled,
};
use gpui_component::{h_flex, v_flex};

use super::cloud_provider_form::logo_chip_button;
use super::server_view::{caption, input_box, mono_text, text_button};
use super::RootView;
use crate::cloud_state::data_egress_notice_text;
use crate::launch_cloud_reducer::models_cached_label;
use crate::launch_cloud_state::{CloudBusyKind, LaunchTab};
use crate::theme::Theme;

pub(super) fn launch_tab_strip(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    h_flex()
        .gap(px(theme.space_2))
        .flex_wrap()
        .child(
            super::page_tabs::page_tab_button(
                "launch-tab-local",
                "Local model",
                this.cloud_ui.tab == LaunchTab::LocalModel,
                theme,
            )
            .debug_selector(|| "launch-tab-local".to_string())
            .on_click(
                cx.listener(|this, _e, _w, cx| this.cloud_select_tab(LaunchTab::LocalModel, cx)),
            ),
        )
        .child(
            super::page_tabs::page_tab_button(
                "launch-tab-cloud",
                "Cloud provider",
                this.cloud_ui.tab == LaunchTab::CloudProvider,
                theme,
            )
            .debug_selector(|| "launch-tab-cloud".to_string())
            .on_click(
                cx.listener(|this, _e, _w, cx| this.cloud_select_tab(LaunchTab::CloudProvider, cx)),
            ),
        )
        .into_any_element()
}

pub(super) fn launch_cloud_body(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let s = &this.cloud_ui;
    let selected_row = s
        .selected_row_id
        .as_ref()
        .and_then(|id| s.rows.iter().find(|r| &r.id == id))
        .or_else(|| s.rows.first());

    let egress = data_egress_notice_text();
    let manage_btn = text_button("cloud-manage-open", "Manage providers", false, theme)
        .track_focus(&this.cloud_inputs.focus_manage)
        .debug_selector(|| "cloud-manage-open".to_string())
        .on_click(cx.listener(|this, _e, _w, cx| this.cloud_open_providers_page(cx)));

    let mut col = v_flex()
        .id("cloud-provider-panel")
        .debug_selector(|| "cloud-provider-panel".to_string())
        .w_full()
        .min_w(px(0.0))
        .gap(px(theme.space_3))
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(theme.space_3))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child("Cloud provider models"),
                )
                .child(manage_btn)
                .child(caption(format!("Saved providers: {}", s.rows.len()), theme)),
        )
        .child(
            div()
                .id("cloud-egress-notice")
                .debug_selector(|| "cloud-egress-notice".to_string())
                .role(Role::Status)
                .aria_label(egress.to_string())
                .w_full()
                .min_w(px(0.0))
                .rounded(px(theme.radius_interactive))
                .bg(t.surface_raised)
                .border_1()
                .border_color(t.border)
                .px_3()
                .py_2()
                .text_xs()
                .text_color(t.text_secondary)
                .child(egress.to_string()),
        );

    if s.rows.is_empty() {
        col = col.child(
            v_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(theme.space_2))
                .rounded(px(theme.radius_card))
                .border_1()
                .border_color(t.border)
                .bg(t.surface_raised)
                .p_3()
                .child(caption("No saved cloud providers yet.".to_string(), theme))
                .child(caption(
                    "Create and test a provider on the Providers page, then select it here to launch."
                        .to_string(),
                    theme,
                ))
                .child(
                    text_button("cloud-launch-open-providers-empty", "Open Providers page", false, theme)
                        .debug_selector(|| "cloud-launch-open-providers-empty".to_string())
                        .on_click(cx.listener(|this, _e, _w, cx| {
                            this.cloud_open_providers_page(cx)
                        })),
                ),
        );
    } else {
        let mut row_chips = h_flex()
            .flex_wrap()
            .gap(px(theme.space_2))
            .items_center()
            .child(caption("Saved providers:".to_string(), theme));
        for r in &s.rows {
            let rid = r.id.clone();
            let is_sel = selected_row.map(|sr| sr.id.as_str()) == Some(r.id.as_str());
            let rsel = format!("cloud-launch-row-{}", r.id);
            let aria = format!("Select cloud provider {}", r.display_name);
            row_chips = row_chips.child(
                logo_chip_button(&rsel, &r.display_name, &r.preset_id, is_sel, theme)
                    .aria_label(aria)
                    .debug_selector(move || rsel.clone())
                    .on_click(
                        cx.listener(move |this, _e, _w, cx| this.cloud_select_row(rid.clone(), cx)),
                    ),
            );
        }
        col = col.child(row_chips);
    }

    let mut detail = v_flex().w_full().min_w(px(0.0)).gap(px(theme.space_1));
    if let Some(row) = selected_row {
        detail = detail
            .child(caption(
                format!("Selected provider: {}", row.display_name),
                theme,
            ))
            .child(mono_text(row.base_url.clone(), theme))
            .child(caption(row.region_hint.clone(), theme));
        if let Some(w) = &row.cleartext_warning {
            detail = detail.child(caption(w.clone(), theme));
        }
        let count_lbl = models_cached_label(row.models.len(), row.models_fetched_at_ms.is_some());
        detail = detail.child(caption(count_lbl, theme));
        if let Some(note) = s.stale_models_rows.get(&row.id) {
            detail = detail.child(caption(note.clone(), theme));
        }
        let row_status = s
            .row_test_status
            .get(&row.id)
            .cloned()
            .unwrap_or_else(|| row.status_text.clone());
        detail = detail.child(div().text_xs().text_color(t.text_primary).child(row_status));
    } else {
        detail = detail.child(caption(
            "Select a saved provider or add one via Manage providers.".to_string(),
            theme,
        ));
    }
    col = col.child(detail);

    let filter_label = label_pair("Filter models", theme);
    col = col.child(
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(theme.space_1))
            .child(filter_label)
            .child(
                div()
                    .id("cloud-model-filter-sel")
                    .debug_selector(|| "cloud-model-filter-input".to_string())
                    .w_full()
                    .child(input_box(&this.cloud_inputs.model_filter, theme)),
            ),
    );

    let base_models: Vec<tessari_chat_types::CloudModelOption> =
        selected_row.map(|r| r.models.clone()).unwrap_or_default();
    let q = s.model_filter.trim().to_ascii_lowercase();
    let filtered: Vec<&tessari_chat_types::CloudModelOption> = base_models
        .iter()
        .filter(|m| q.is_empty() || m.id.to_ascii_lowercase().contains(&q))
        .collect();

    if filtered.is_empty() && !q.is_empty() {
        col = col
            .child(caption(
                format!("No models matching \"{}\".", s.model_filter),
                theme,
            ))
            .child(caption(
                "Try a shorter model id or fetch the latest list from the provider.".to_string(),
                theme,
            ))
            .child(
                text_button("cloud-clear-filter-btn", "Clear filter", false, theme)
                    .debug_selector(|| "cloud-clear-filter".to_string())
                    .on_click(cx.listener(|this, _e, _w, cx| this.cloud_clear_filter(cx))),
            );
    } else {
        let mut list_col = v_flex().w_full().gap(px(theme.space_1));
        for (idx, m) in filtered.iter().take(50).enumerate() {
            let mid = m.id.clone();
            let label = if s.model_id == m.id {
                format!("{} (selected)", m.id)
            } else {
                m.id.clone()
            };
            let aria = format!("Use model {}", m.id);
            let btn_id = format!("cloud-model-btn-{idx}");
            list_col = list_col.child(
                text_button(&btn_id, &label, false, theme)
                    .aria_label(aria)
                    .debug_selector(move || format!("cloud-model-item-{idx}"))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.cloud_picker_model(mid.clone(), cx)
                    })),
            );
        }
        col = col.child(list_col);
    }

    col = col.child(
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(theme.space_1))
            .child(label_pair("Model ID", theme))
            .child(
                div()
                    .id("cloud-model-id-sel")
                    .debug_selector(|| "cloud-model-id-input".to_string())
                    .w_full()
                    .child(input_box(&this.cloud_inputs.model_id, theme)),
            )
            .child(caption("Default for Kimi subscription is k3.2-flash. Pick from the list above or type any model ID.".to_string(), theme)),
    );

    let conn_busy = s.is_busy(CloudBusyKind::Connect, "connect");
    let conn_label = if conn_busy {
        "Connecting..."
    } else {
        "Connect cloud model"
    };
    let connect_disabled = s.model_id.trim().is_empty() || selected_row.is_none() || conn_busy;
    let conn_btn = text_button("cloud-connect-btn", conn_label, true, theme)
        .debug_selector(|| "cloud-connect-btn".to_string())
        .aria_label(conn_label);
    let conn_btn = if connect_disabled {
        conn_btn.opacity(0.6)
    } else {
        conn_btn.on_click(cx.listener(|this, _e, _w, cx| this.cloud_start_connect(cx)))
    };

    let mut actions = h_flex()
        .flex_wrap()
        .gap(px(theme.space_2))
        .items_center()
        .child(conn_btn);
    if connect_disabled {
        let why = if s.model_id.trim().is_empty() {
            "Enter or choose a model ID to connect"
        } else if selected_row.is_none() {
            "Save or select a provider row first"
        } else {
            "Connect in progress"
        };
        actions = actions.child(caption(why.to_string(), theme));
    }
    col = col.child(actions);

    let status_text = s.status_line.clone().or_else(|| {
        s.test_status
            .as_ref()
            .map(|t| format!("{} - {}", t.status_text, t.detail))
    });
    if let Some(st) = status_text {
        col = col.child(
            div()
                .id("cloud-launch-status")
                .debug_selector(|| "cloud-launch-status".to_string())
                .role(Role::Status)
                .aria_label(st.clone())
                .text_xs()
                .text_color(t.text_primary)
                .child(st),
        );
    }

    col.into_any_element()
}

fn label_pair(text: &str, theme: &Theme) -> gpui::Div {
    div()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.colors.text_primary)
        .child(text.to_string())
}

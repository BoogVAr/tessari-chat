//! Cloud providers management page (cards, status and classified empty states).

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::{h_flex, v_flex};
use tessari_chat_types::cloud_preset_catalog;

use super::cloud_provider_form::{cloud_manage_form, logo_chip_button, provider_logo_element};
use super::server_view::{caption, mono_text, text_button};
use super::RootView;
use crate::cloud_state::{data_egress_notice_text, CloudProviderRowData};
use crate::launch_cloud_reducer::{empty_state_copy, empty_state_kind, models_cached_label};
use crate::launch_cloud_state::{CloudBusyKind, EmptyCloudKind};
use crate::theme::Theme;

pub(super) fn cloud_manage_panel(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let s = &this.cloud_ui;
    let egress = data_egress_notice_text();

    let mut panel = v_flex()
        .id("cloud-manage-scroll")
        .debug_selector(|| "cloud-manage-scroll".to_string())
        .flex_1()
        .h_full()
        .overflow_y_scroll()
        .p_6()
        .gap(px(theme.space_4))
        .min_w(px(0.0))
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(theme.space_3))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child("Cloud providers"),
                )
                .child(
                    text_button("cloud-manage-back", "Back to launch", false, theme)
                        .track_focus(&this.cloud_inputs.focus_back)
                        .debug_selector(|| "cloud-manage-back".to_string())
                        .on_click(cx.listener(|this, _e, w, cx| this.cloud_close_manage(w, cx))),
                ),
        )
        .child(
            div()
                .id("cloud-manage-egress")
                .debug_selector(|| "cloud-manage-egress".to_string())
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

    let mut chips = h_flex().flex_wrap().gap(px(theme.space_2));
    for p in cloud_preset_catalog() {
        let pid = p.id.to_string();
        let chip_id = format!("cloud-preset-{}", p.id);
        let chip_sel = chip_id.clone();
        let sel = s.selected_preset_id == p.id;
        chips =
            chips.child(
                logo_chip_button(&chip_id, p.short_label, p.id, sel, theme)
                    .debug_selector(move || chip_sel.clone())
                    .on_click(cx.listener(move |this, _e, w, cx| {
                        this.cloud_open_add_form(pid.clone(), w, cx)
                    })),
            );
    }
    chips = chips.child(
        logo_chip_button(
            "cloud-preset-custom",
            "Custom",
            "custom",
            s.selected_preset_id == "custom",
            theme,
        )
        .debug_selector(|| "cloud-preset-custom".to_string())
        .on_click(cx.listener(|this, _e, w, cx| {
            this.cloud_open_add_form("custom".to_string(), w, cx);
        })),
    );

    let selected_name = cloud_preset_catalog()
        .iter()
        .find(|p| p.id == s.selected_preset_id)
        .map(|p| p.short_label)
        .unwrap_or("Custom endpoint");
    panel = panel
        .child(caption(
            format!("Choose a preset to configure (selected: {selected_name}):"),
            theme,
        ))
        .child(chips)
        .child(
            text_button("cloud-add-provider-btn", "+ Add provider", false, theme)
                .track_focus(&this.cloud_inputs.focus_add)
                .debug_selector(|| "cloud-add-provider-btn".to_string())
                .on_click(cx.listener(|this, _e, w, cx| {
                    let pid = this.cloud_ui.selected_preset_id.clone();
                    this.cloud_open_add_form(pid, w, cx);
                })),
        );

    if s.form_open {
        panel = panel.child(cloud_manage_form(this, theme, cx));
    }

    if let Some(line) = &s.status_line {
        panel = panel.child(
            div()
                .id("cloud-status-line")
                .debug_selector(|| "cloud-status-line".to_string())
                .role(Role::Status)
                .aria_label(line.clone())
                .text_xs()
                .text_color(t.text_primary)
                .child(line.clone()),
        );
    }

    if s.rows_loading && s.rows.is_empty() {
        panel = panel.child(caption("Loading saved providers...".to_string(), theme));
    } else if let Some(kind) = empty_state_kind(s, s.rows.len()).filter(|k| {
        matches!(
            k,
            EmptyCloudKind::FirstUse | EmptyCloudKind::UserCleared | EmptyCloudKind::ErrorEmpty
        )
    }) {
        let (reason, value, action) = empty_state_copy(kind, "");
        panel = panel
            .child(caption(reason, theme))
            .child(caption(value, theme));
        if kind == EmptyCloudKind::ErrorEmpty {
            panel = panel.child(
                text_button("cloud-retry-rows", "Retry loading providers", false, theme)
                    .debug_selector(|| "cloud-retry-rows".to_string())
                    .on_click(cx.listener(|this, _e, _w, cx| this.cloud_refresh_rows(cx))),
            );
        } else {
            panel = panel.child(
                text_button("cloud-empty-add-btn", &action, false, theme)
                    .debug_selector(|| "cloud-empty-add-btn".to_string())
                    .on_click(cx.listener(|this, _e, w, cx| {
                        let pid = this.cloud_ui.selected_preset_id.clone();
                        this.cloud_open_add_form(pid, w, cx);
                    })),
            );
        }
    } else {
        for row in &s.rows {
            panel = panel.child(provider_card(row, this, theme, cx));
        }
    }

    panel.into_any_element()
}

fn provider_card(
    row: &CloudProviderRowData,
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let s = &this.cloud_ui;
    let cid = row.id.clone();
    let cid_debug = row.id.clone();
    let status = s
        .row_test_status
        .get(&row.id)
        .cloned()
        .unwrap_or_else(|| row.status_text.clone());
    let count_txt = models_cached_label(row.models.len(), row.models_fetched_at_ms.is_some());
    let test_busy = s.is_busy(CloudBusyKind::Test, &row.id);
    let fetch_busy = s.is_busy(CloudBusyKind::Fetch, &row.id);

    let test_btn = text_button(
        &format!("cloud-test-{}", row.id),
        if test_busy { "Testing..." } else { "Test" },
        false,
        theme,
    )
    .debug_selector({
        let c = row.id.clone();
        move || format!("cloud-test-{c}")
    });
    let test_btn = if test_busy {
        test_btn.opacity(0.6)
    } else {
        let id = row.id.clone();
        test_btn
            .on_click(cx.listener(move |this, _e, _w, cx| this.cloud_start_test(id.clone(), cx)))
    };

    let fetch_btn = text_button(
        &format!("cloud-fetch-{}", row.id),
        if fetch_busy {
            "Fetching models..."
        } else {
            "Fetch"
        },
        false,
        theme,
    )
    .debug_selector({
        let c = row.id.clone();
        move || format!("cloud-fetch-{c}")
    });
    let fetch_btn = if fetch_busy {
        fetch_btn.opacity(0.6)
    } else {
        let id = row.id.clone();
        fetch_btn
            .on_click(cx.listener(move |this, _e, _w, cx| this.cloud_start_fetch(id.clone(), cx)))
    };

    let eid = row.id.clone();
    let did = row.id.clone();
    let mut card = v_flex()
        .id(SharedString::from(format!("cloud-card-id-{}", row.id)))
        .debug_selector(move || format!("cloud-card-{cid_debug}"))
        .role(Role::Group)
        .aria_label(format!("{} provider settings", row.display_name))
        .w_full()
        .min_w(px(0.0))
        .rounded(px(theme.radius_card))
        .bg(t.surface_raised)
        .border_1()
        .border_color(t.border)
        .px_4()
        .py_3()
        .gap(px(theme.space_2))
        .child(
            h_flex()
                .items_center()
                .flex_wrap()
                .gap(px(theme.space_2))
                .child(provider_logo_element(&row.preset_id, t.text_primary))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child(row.display_name.clone()),
                )
                .child(caption(row.preset_id.clone(), theme)),
        )
        .child(mono_text(row.base_url.clone(), theme))
        .child(caption(status, theme))
        .child(if row.has_api_key {
            caption("Saved key: ****".to_string(), theme)
        } else {
            caption("Not configured - no API key saved".to_string(), theme)
        })
        .child(caption(count_txt, theme));

    if let Some(note) = s.stale_models_rows.get(&row.id) {
        card = card.child(caption(note.clone(), theme));
    }

    card = card.child(
        h_flex()
            .flex_wrap()
            .gap(px(theme.space_2))
            .items_center()
            .child(
                text_button(&format!("cloud-edit-{}", row.id), "Edit", false, theme)
                    .debug_selector({
                        let id = row.id.clone();
                        move || format!("cloud-edit-{id}")
                    })
                    .on_click(cx.listener(move |this, _e, w, cx| {
                        this.cloud_open_edit_form(eid.clone(), w, cx)
                    })),
            )
            .child(test_btn)
            .child(fetch_btn)
            .child(
                text_button(&format!("cloud-delete-{}", row.id), "Delete", false, theme)
                    .debug_selector({
                        let id = row.id.clone();
                        move || format!("cloud-delete-{id}")
                    })
                    .on_click(
                        cx.listener(move |this, _e, _w, cx| this.cloud_ask_delete(did.clone(), cx)),
                    ),
            ),
    );

    if s.confirm_delete_id.as_deref() == Some(row.id.as_str()) {
        let cid_confirm = row.id.clone();
        let cid_cancel = row.id.clone();
        let text = format!(
            "Delete saved provider \"{}\"? Stored API key and cached models for this entry will be removed. Active chat engine keeps running until you switch or stop it.",
            row.display_name
        );
        let del_id = row.id.clone();
        card = card.child(caption(text, theme)).child(
            h_flex()
                .flex_wrap()
                .gap(px(theme.space_2))
                .child(
                    text_button("cloud-confirm-delete", "Delete provider", false, theme)
                        .debug_selector(move || format!("cloud-confirm-delete-{cid_confirm}"))
                        .on_click(cx.listener(move |this, _e, _w, cx| {
                            this.cloud_confirm_delete(del_id.clone(), cx)
                        })),
                )
                .child(
                    text_button("cloud-cancel-delete", "Cancel", false, theme)
                        .debug_selector(move || format!("cloud-cancel-delete-{cid_cancel}"))
                        .on_click(cx.listener(|this, _e, _w, cx| this.cloud_cancel_delete(cx))),
                ),
        );
    }
    let _ = cid;
    card.into_any_element()
}

//! Settings `Add host` flow (`Add from ~/.ssh/config` and `Add manually` tabs, `SH4`).

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled,
};
use gpui_component::{h_flex, v_flex};

use crate::ssh_state::{
    candidate_subtitle, AddHostMode, ADDED_LABEL, TAB_CONFIG_LABEL, TAB_MANUAL_LABEL,
};
use crate::theme::Theme;

use super::settings_ssh::{labeled_input, small_button};
use super::RootView;

pub(crate) fn add_host_view(
    this: &mut RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let is_cfg = this.ssh_ui.add_mode == AddHostMode::FromConfig;
    let tabs = h_flex()
        .gap(px(theme.space_2))
        .items_center()
        .child(
            super::page_tabs::page_tab_button(
                "ssh-tab-config-dom",
                TAB_CONFIG_LABEL,
                is_cfg,
                theme,
            )
            .debug_selector(|| "ssh-tab-config".to_string())
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.ssh_select_add_mode(AddHostMode::FromConfig, cx);
            })),
        )
        .child(
            super::page_tabs::page_tab_button(
                "ssh-tab-manual-dom",
                TAB_MANUAL_LABEL,
                !is_cfg,
                theme,
            )
            .debug_selector(|| "ssh-tab-manual".to_string())
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.ssh_select_add_mode(AddHostMode::Manual, cx);
            })),
        );

    let mut col = v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(theme.space_3))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(theme.space_3))
                .child(small_button(
                    "ssh-back-dom".to_string(),
                    "ssh-back-btn".to_string(),
                    "<- Back".to_string(),
                    false,
                    theme,
                    cx,
                    |this, cx| this.ssh_close_add_host(cx),
                ))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.text_primary)
                        .child("Add host"),
                ),
        )
        .child(tabs);

    if is_cfg {
        return config_tab_body(this, col, theme, cx).into_any_element();
    }

    col = col
        .child(labeled_input(
            "Alias / Name",
            "ssh-in-name",
            &this.ssh_inputs.name,
            theme,
        ))
        .child(labeled_input(
            "Hostname",
            "ssh-in-hostname",
            &this.ssh_inputs.hostname,
            theme,
        ))
        .child(labeled_input(
            "Port",
            "ssh-in-port",
            &this.ssh_inputs.port,
            theme,
        ))
        .child(labeled_input(
            "Username (optional)",
            "ssh-in-user",
            &this.ssh_inputs.username,
            theme,
        ))
        .child(labeled_input(
            "Identity file path (optional)",
            "ssh-in-identity",
            &this.ssh_inputs.identity,
            theme,
        ));
    if let Some(err) = &this.ssh_ui.manual_error {
        col = col.child(
            div()
                .id("ssh-manual-error")
                .debug_selector(|| "ssh-manual-error".to_string())
                .w_full()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_primary)
                .child(format!("Error: {err}")),
        );
    }
    col.child(small_button(
        "ssh-manual-save-dom".to_string(),
        "ssh-manual-save".to_string(),
        "Save host".to_string(),
        true,
        theme,
        cx,
        |this, cx| this.ssh_manual_save(cx),
    ))
    .into_any_element()
}

fn config_tab_body(
    this: &RootView,
    mut col: gpui::Div,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::Div {
    let t = theme.colors;
    col =
        col.child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(div().text_xs().text_color(t.text_secondary).child(
                    "Read-only preview of ~/.ssh/config (wildcards excluded, Include skipped).",
                ))
                .child(small_button(
                    "ssh-refresh-dom".to_string(),
                    "ssh-refresh-config".to_string(),
                    "Refresh".to_string(),
                    false,
                    theme,
                    cx,
                    |this, cx| this.ssh_refresh_candidates(cx),
                )),
        );
    if let Some(err) = &this.ssh_ui.general_error {
        col = col.child(
            div()
                .w_full()
                .text_xs()
                .text_color(t.text_primary)
                .child(format!("Error: {err}")),
        );
    }
    if this.ssh_ui.candidates.is_empty() {
        return col.child(
            div()
                .id("ssh-config-empty")
                .debug_selector(|| "ssh-config-empty".to_string())
                .w_full()
                .text_xs()
                .text_color(t.text_secondary)
                .child("No concrete SSH hosts found in ~/.ssh/config yet."),
        );
    }
    for cand in &this.ssh_ui.candidates {
        let alias = cand.alias.clone();
        let added = this.ssh_ui.is_added(&alias);
        let row_sel = format!("ssh-row-{alias}");
        let mut row = h_flex()
            .id(SharedString::from(format!("ssh-cand-dom-{alias}")))
            .debug_selector(move || row_sel.clone())
            .w_full()
            .items_center()
            .justify_between()
            .rounded(px(theme.radius_card))
            .border_1()
            .border_color(t.border)
            .bg(t.surface_raised)
            .p_3()
            .gap(px(theme.space_2))
            .child(
                v_flex()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.text_primary)
                            .child(alias.clone()),
                    )
                    .child(div().text_xs().text_color(t.text_secondary).child(format!(
                        "{}  port {}",
                        candidate_subtitle(cand),
                        cand.port
                    ))),
            );
        if added {
            let added_sel = format!("ssh-added-{alias}");
            row = row.child(
                div()
                    .id(SharedString::from(format!("ssh-added-dom-{alias}")))
                    .debug_selector(move || added_sel.clone())
                    .w(px(72.0))
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text_primary)
                    .child(ADDED_LABEL),
            );
        } else {
            row = row.child(small_button(
                format!("ssh-add-cand-dom-{alias}"),
                format!("ssh-add-cand-{alias}"),
                "Add".to_string(),
                true,
                theme,
                cx,
                {
                    let alias = alias.clone();
                    move |this, cx| this.ssh_import_candidate(alias.clone(), cx)
                },
            ));
        }
        col = col.child(row);
    }
    col
}

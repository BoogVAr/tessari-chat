//! Tab chip bars and catalog cards shared by Model Search and Library.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex};

use crate::model_tabs::{download_size_label, filter_strata_rows, format_byte_size, ModelTab};
use crate::theme::Theme;

use super::RootView;

/// Tab chips for `All` / `Tessari.AI` / `Strata` in search (`library = false`) or Library.
pub(super) fn model_tab_chips(
    _this: &RootView,
    selected: ModelTab,
    library: bool,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let prefix = if library { "library-tab" } else { "search-tab" };
    h_flex()
        .gap(px(theme.space_2))
        .children(ModelTab::ALL.into_iter().map(|tab| {
            let is_selected = selected == tab;
            let label = tab.label();
            div()
                .id(SharedString::from(format!("{prefix}-{label}")))
                .role(Role::Tab)
                .aria_label(format!("{label} tab"))
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_3()
                .py_1p5()
                .text_sm()
                .font_weight(if is_selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(if is_selected {
                    t.accent
                } else {
                    t.surface_raised
                })
                .border_1()
                .border_color(if is_selected { t.accent } else { t.border })
                .text_color(if is_selected {
                    t.text_on_accent
                } else {
                    t.text_primary
                })
                .child(label)
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    let msg = if library {
                        crate::app::Message::SelectLibraryTab(tab)
                    } else {
                        crate::app::Message::SelectCatalogTab(tab)
                    };
                    this.dispatch(msg, cx);
                }))
        }))
        .into_any_element()
}

/// Honest empty state for the Tessari.AI account (no fake models).
pub(super) fn tessari_ai_empty_state(
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    v_flex()
        .gap(px(theme.space_2))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_4()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_primary)
                .child("No public models on Tessari.AI yet"),
        )
        .child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child("This Hugging Face account is empty for now. Our models will appear here after we design and build our own engine."),
        )
        .child(
            div()
                .id("tessari-ai-open-account")
                .role(Role::Button)
                .aria_label("Open huggingface.co/tessari-ai")
                .cursor_pointer()
                .w(px(230.0))
                .mt_1()
                .rounded(px(theme.radius_interactive))
                .px_3()
                .py_1p5()
                .text_xs()
                .bg(t.surface_hover)
                .text_color(t.text_primary)
                .child("Open huggingface.co/tessari-ai")
                .on_click(cx.listener(|_, _event, _window, cx| {
                    cx.open_url("https://huggingface.co/tessari-ai");
                })),
        )
        .into_any_element()
}

/// Rows of the official Strata catalog filtered by the search box text.
pub(super) fn strata_catalog_rows(
    this: &RootView,
    query: &str,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> Vec<gpui::AnyElement> {
    let t = theme.colors;
    let mut out: Vec<gpui::AnyElement> = Vec::new();
    out.push(
        h_flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .text_color(t.text_secondary)
                    .child("Official Strata catalog - downloads go to models/strata/<model>"),
            )
            .child(
                div()
                    .id("strata-catalog-refresh")
                    .role(Role::Button)
                    .aria_label("Refresh Strata catalog")
                    .cursor_pointer()
                    .rounded(px(theme.radius_interactive))
                    .px_2p5()
                    .py_1()
                    .text_xs()
                    .bg(t.surface_raised)
                    .text_color(t.text_primary)
                    .child("Refresh catalog")
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.load_strata_catalog(cx);
                    })),
            )
            .into_any_element(),
    );

    if this.state.strata_catalog_loading && this.state.strata_catalog.is_empty() {
        out.push(
            div()
                .text_sm()
                .text_color(t.text_secondary)
                .child("Loading official Strata catalog...")
                .into_any_element(),
        );
        return out;
    }

    let rows = filter_strata_rows(&this.state.strata_catalog, query);
    if rows.is_empty() {
        out.push(
            div()
                .text_sm()
                .text_color(t.text_secondary)
                .child(if this.state.strata_catalog.is_empty() {
                    "Strata catalog is empty or could not be loaded. Click Refresh catalog."
                } else {
                    "No Strata models match this filter."
                })
                .into_any_element(),
        );
        return out;
    }

    for row in rows {
        let key = format!("strata/{}", row.catalog_id);
        let download = this.state.downloads.iter().find(|d| d.key == key);
        let right = match download {
            Some(d) if d.done => div()
                .text_xs()
                .text_color(t.text_secondary)
                .child("Downloaded")
                .into_any_element(),
            Some(d) => {
                let progress = format!(
                    "{} / {}",
                    format_byte_size(d.downloaded),
                    d.total
                        .map(format_byte_size)
                        .unwrap_or_else(|| "size unknown".to_string())
                );
                let cancel_key = key.clone();
                v_flex()
                    .items_end()
                    .gap(px(2.0))
                    .child(div().text_xs().text_color(t.text_secondary).child(progress))
                    .child(
                        div()
                            .id(SharedString::from(format!("cancel-{}", row.catalog_id)))
                            .role(Role::Button)
                            .aria_label("Cancel Strata download")
                            .cursor_pointer()
                            .text_xs()
                            .text_color(t.text_primary)
                            .child("Cancel")
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                this.cancel_download(&cancel_key, cx);
                            })),
                    )
                    .into_any_element()
            }
            None => {
                let item = row.clone();
                Button::new(SharedString::from(format!("strata-dl-{}", row.catalog_id)))
                    .primary()
                    .label("Download")
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.download_strata_row(item.clone(), cx);
                    }))
                    .into_any_element()
            }
        };
        let mut meta = format!(
            "{} | {}",
            download_size_label(row.download_bytes),
            row.on_this_pc
        );
        if let Some(ram) = row.ram_needed_gb {
            meta = format!("{meta} | RAM ~{ram:.0} GB");
        }
        if row.installed {
            meta = format!("{meta} | Installed");
        }
        out.push(
            v_flex()
                .gap(px(theme.space_2))
                .rounded(px(theme.radius_card))
                .border_1()
                .border_color(t.border)
                .bg(t.surface_raised)
                .px_4()
                .py_3()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(theme.space_3))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text_primary)
                                .child(format!("{} | {}", row.family_title, row.model)),
                        )
                        .child(right),
                )
                .child(div().text_xs().text_color(t.text_primary).child(meta))
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(row.about),
                )
                .into_any_element(),
        );
    }
    out
}

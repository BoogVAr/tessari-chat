//! Strata family cards with an in-place variant picker (mirrors HF repo `download_options`).

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex};

use crate::app::Message;
use crate::model_tabs::{
    download_size_label, format_byte_size, strata_family_meta_label, strata_variant_by_choice,
    StrataFamilyGroup,
};
use crate::theme::Theme;

use super::RootView;

/// One family row plus its expanded variant picker when selected.
pub(super) fn family_card(
    this: &RootView,
    group: &StrataFamilyGroup,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let is_selected = this.state.strata_selected_family.as_deref() == Some(group.family.as_str());
    let family_id = group.family.clone();
    let aria = if is_selected {
        format!("Collapse {} variants", group.family_title)
    } else {
        format!("Expand {} variants", group.family_title)
    };
    v_flex()
        .gap(px(theme.space_2))
        .child(
            div()
                .id(SharedString::from(format!(
                    "strata-family-{}",
                    group.family
                )))
                .role(Role::Button)
                .aria_label(aria)
                .cursor_pointer()
                .w_full()
                .items_center()
                .gap(px(theme.space_3))
                .rounded(px(theme.radius_card))
                .bg(if is_selected {
                    t.surface_hover
                } else {
                    t.surface_raised
                })
                .border_1()
                .border_color(if is_selected { t.accent } else { t.border })
                .px_4()
                .py_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(if is_selected { "v" } else { ">" }),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text_primary)
                                .child(group.family_title.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_secondary)
                                .child(strata_family_meta_label(group)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(if is_selected {
                            "Hide variants"
                        } else {
                            "Choose variant"
                        }),
                )
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.dispatch(Message::SelectStrataFamily(family_id.clone()), cx);
                })),
        )
        .children(if is_selected {
            Some(variant_options(this, group, theme, cx))
        } else {
            None
        })
        .into_any_element()
}

/// Expanded family body: variant details, select dropdown + Download (HF pattern).
fn variant_options(
    this: &RootView,
    group: &StrataFamilyGroup,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let chosen =
        strata_variant_by_choice(&group.variants, this.state.strata_variant_choice.as_deref())
            .cloned();
    let Some(chosen) = chosen else {
        return div().into_any_element();
    };
    let detail = |label: &str, value: String| {
        v_flex()
            .gap(px(2.0))
            .child(
                div()
                    .text_xs()
                    .text_color(t.text_secondary)
                    .child(label.to_string()),
            )
            .child(div().text_sm().text_color(t.text_primary).child(value))
    };

    let ram_label = chosen
        .ram_needed_gb
        .map(|ram| format!("~{ram:.0} GB"))
        .unwrap_or_else(|| "unknown".to_string());
    let pc_label = if chosen.on_this_pc.trim().is_empty() {
        "unknown".to_string()
    } else if chosen.installed {
        format!("{} | Installed", chosen.on_this_pc)
    } else {
        chosen.on_this_pc.clone()
    };

    let key = format!("strata/{}", chosen.catalog_id);
    let download = this.state.downloads.iter().find(|d| d.key == key);
    let download_control = match download {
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
                        .id(SharedString::from(format!(
                            "strata-cancel-{}",
                            chosen.catalog_id
                        )))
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
            let row_for_dl = chosen.clone();
            Button::new(SharedString::from(format!(
                "strata-dl-{}",
                chosen.catalog_id
            )))
            .primary()
            .label("Download")
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.download_strata_row(row_for_dl.clone(), cx);
            }))
            .into_any_element()
        }
    };

    let select_label = format!(
        "{} | {}",
        chosen.model,
        download_size_label(chosen.download_bytes)
    );

    v_flex()
        .ml(px(24.0))
        .gap(px(theme.space_3))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    v_flex()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_primary)
                                .child(group.family_title.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_secondary)
                                .child("Official Strata catalog"),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(format!("Saves to models/strata/{}", chosen.catalog_id)),
                ),
        )
        .child(
            h_flex()
                .gap(px(theme.space_6))
                .child(detail("Variant", chosen.model.clone()))
                .child(detail(
                    "Download size",
                    download_size_label(chosen.download_bytes),
                ))
                .child(detail("RAM needed", ram_label))
                .child(detail("This PC", pc_label)),
        )
        .child(
            v_flex()
                .gap(px(theme.space_3))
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
                        .child("Download Options"),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(theme.space_3))
                        .child(
                            div()
                                .id("strata-variant-select")
                                .role(Role::Button)
                                .aria_label("Choose Strata variant size or quantization")
                                .cursor_pointer()
                                .flex_1()
                                .rounded(px(theme.radius_interactive))
                                .border_1()
                                .border_color(t.border)
                                .px_2p5()
                                .py_1p5()
                                .text_sm()
                                .text_color(t.text_primary)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(select_label)
                                        .child(div().text_xs().child(
                                            if this.state.strata_variant_menu_open {
                                                "v"
                                            } else {
                                                ">"
                                            },
                                        )),
                                )
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.dispatch(Message::ToggleStrataVariantMenu, cx);
                                })),
                        )
                        .child(download_control),
                )
                .children(if this.state.strata_variant_menu_open {
                    Some(variant_select_menu(this, &group.variants, theme, cx))
                } else {
                    None
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(chosen.about),
                ),
        )
        .into_any_element()
}

/// Inline scrollable variant list (matches HF `file_select_menu` placement inside scroll view).
fn variant_select_menu(
    this: &RootView,
    variants: &[crate::model_tabs::StrataCatalogRow],
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let selected = this.state.strata_variant_choice.clone();
    v_flex()
        .id("strata-variant-menu")
        .track_scroll(&this.strata_variant_scroll)
        .on_scroll(
            |_: &gpui::ScrollEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                cx.stop_propagation();
            },
        )
        .max_h(px(240.0))
        .overflow_y_scroll()
        .gap(px(2.0))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_1()
        .children(variants.iter().map(|variant| {
            let is_selected = selected.as_deref() == Some(variant.catalog_id.as_str());
            let id = variant.catalog_id.clone();
            let aria = format!(
                "Select variant {} {}",
                variant.model,
                download_size_label(variant.download_bytes)
            );
            div()
                .id(SharedString::from(format!(
                    "strata-pick-{}",
                    variant.catalog_id
                )))
                .role(Role::Button)
                .aria_label(aria)
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_2p5()
                .py_1p5()
                .text_sm()
                .bg(if is_selected {
                    t.surface_hover
                } else {
                    gpui::transparent_black()
                })
                .text_color(t.text_primary)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(if is_selected {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .child(format!(
                                    "{} | {}",
                                    variant.model,
                                    download_size_label(variant.download_bytes)
                                )),
                        )
                        .child(if is_selected { "Selected" } else { "" }),
                )
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.dispatch(Message::SelectStrataVariant(id.clone()), cx);
                }))
        }))
        .into_any_element()
}

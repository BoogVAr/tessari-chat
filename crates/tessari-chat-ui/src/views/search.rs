//! Model Search view: online catalog (Hugging Face) search, repo details,
//! and GGUF quant-variant downloads.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{h_flex, v_flex};

use super::stats::format_count;
use super::RootView;

/// The catalog panel: search box, result rows, expanded download options.
pub(super) fn search_panel(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    v_flex()
        .flex_1()
        .h_full()
        .p_6()
        .gap(px(theme.space_4))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_primary)
                .child("Model Search"),
        )
        .child(
            h_flex()
                .on_key_down(
                    cx.listener(|this, event: &gpui::KeyDownEvent, _window, cx| {
                        if event.keystroke.key.as_str() == "enter" {
                            this.run_catalog_search(cx);
                        }
                    }),
                )
                .child(Input::new(&this.catalog_search_input).w(px(420.0))),
        )
        .child(div().text_xs().text_color(t.text_secondary).child(
            if this.state.catalog_searching {
                "Searching…"
            } else {
                "Press Enter to search Hugging Face; click a model to see its download options."
            },
        ))
        .child(
            v_flex()
                .flex_1()
                .gap(px(theme.space_2))
                .overflow_hidden()
                .children(this.state.catalog_results.iter().map(|model| {
                    let repo = model.repo_id.clone();
                    let selected = this.state.catalog_selected.as_deref() == Some(repo.as_str());
                    let short_name = repo.rsplit('/').next().unwrap_or(repo.as_str()).to_string();
                    v_flex()
                        .gap(px(theme.space_2))
                        .child(
                            h_flex()
                                .id(SharedString::from(format!("catalog-{repo}")))
                                .role(Role::Button)
                                .cursor_pointer()
                                .w_full()
                                .items_center()
                                .gap(px(theme.space_3))
                                .rounded(px(theme.radius_card))
                                .bg(if selected {
                                    t.surface_hover
                                } else {
                                    t.surface_raised
                                })
                                .border_1()
                                .border_color(if selected { t.accent } else { t.border })
                                .px_4()
                                .py_3()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.text_secondary)
                                        .child(if selected { "▾" } else { "▸" }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text_primary)
                                        .child(short_name),
                                )
                                .child(div().text_xs().text_color(t.text_secondary).child(format!(
                                    "↓ {} · ♥ {}",
                                    format_count(model.downloads),
                                    format_count(model.likes)
                                )))
                                .on_click(cx.listener(move |this, _event, _window, cx| {
                                    this.select_catalog_repo(repo.clone(), cx);
                                })),
                        )
                        .children(if selected {
                            Some(download_options(
                                this,
                                repo_id_ref(model.repo_id.as_str()),
                                theme,
                                cx,
                            ))
                        } else {
                            None
                        })
                })),
        )
}

fn repo_id_ref(repo: &str) -> &str {
    repo
}

/// The expanded block of a selected repo: details + the GGUF download list.
fn download_options(
    this: &RootView,
    repo: &str,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let repo_owned = repo.to_string();
    let body = if this.state.catalog_loading_files {
        div()
            .text_xs()
            .text_color(t.text_secondary)
            .child("Loading file list…")
            .into_any_element()
    } else if this.state.catalog_files.is_empty() {
        div()
            .text_xs()
            .text_color(t.text_secondary)
            .child("No GGUF files in this repo.")
            .into_any_element()
    } else {
        v_flex()
            .gap(px(theme.space_2))
            .children(this.state.catalog_files.iter().map(|file| {
                let key = format!("{repo_owned}/{}", file.name);
                let download = this.state.downloads.iter().find(|d| d.key == key);
                let size = if file.size_bytes > 0 {
                    format!("{:.2} GB", file.size_bytes as f64 / 1_073_741_824.0)
                } else {
                    "size unknown".to_string()
                };
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(theme.space_3))
                    .child({
                        let file_name = file.name.clone();
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(t.text_primary)
                            .child(file_name)
                    })
                    .child(div().text_xs().text_color(t.text_secondary).child(size))
                    .child(match download {
                        Some(download) if download.done => div()
                            .text_xs()
                            .text_color(t.text_secondary)
                            .child("Downloaded")
                            .into_any_element(),
                        Some(download) => div()
                            .text_xs()
                            .text_color(t.text_secondary)
                            .child(format!(
                                "{:.2} GB…",
                                download.downloaded as f64 / 1_073_741_824.0
                            ))
                            .into_any_element(),
                        None => {
                            let repo_for_button = repo_owned.clone();
                            let file_for_button = file.name.clone();
                            Button::new(SharedString::from(format!("download-{key}")))
                                .primary()
                                .label("Download")
                                .on_click(cx.listener(move |this, _event, _window, cx| {
                                    this.download_catalog_file(
                                        repo_for_button.clone(),
                                        file_for_button.clone(),
                                        cx,
                                    );
                                }))
                                .into_any_element()
                        }
                    })
            }))
            .into_any_element()
    };
    v_flex()
        .ml(px(24.0))
        .gap(px(theme.space_2))
        .child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child(repo.to_string()),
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
                .child(body),
        )
        .into_any_element()
}

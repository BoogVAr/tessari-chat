//! Model Search view: online catalog (Hugging Face) search, repo details,
//! and GGUF quant-variant downloads with a select-style picker.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{h_flex, v_flex};

use super::stats::format_count;
use super::RootView;

/// The catalog panel: search box, scrollable results, download options.
pub(super) fn search_panel(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    v_flex()
        .flex_1()
        .min_h_0()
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
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _window, cx| {
                    if event.keystroke.key.as_str() == "enter" {
                        this.run_catalog_search(cx);
                    }
                }))
                .child(Input::new(&this.catalog_search_input)
                    .appearance(false)
                    .text_color(t.text_primary)
                    .w(px(420.0))),
        )
        .child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child(if this.state.catalog_searching {
                    "Searching…"
                } else {
                    "Popular models by default; press Enter to search Hugging Face. Click a model for download options."
                }),
        )
        .child(
            v_flex()
                .id("catalog-results")
                .flex_1()
                .min_h_0()
                .gap(px(theme.space_2))
                .overflow_y_scroll()
                .children(this.state.catalog_results.iter().map(|model| {
                    let repo = model.repo_id.clone();
                    let selected = this.state.catalog_selected.as_deref() == Some(repo.as_str());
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
                                    v_flex()
                                        .flex_1()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(t.text_primary)
                                                .child(repo.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(t.text_secondary)
                                                .child(format!(
                                                    "↓ {} · ♥ {} · {}",
                                                    format_count(model.downloads),
                                                    format_count(model.likes),
                                                    short_date(model.last_modified.as_deref()),
                                                )),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _event, _window, cx| {
                                    this.select_catalog_repo(repo.clone(), cx);
                                })),
                        )
                        .children(if selected {
                            Some(download_options(this, &model.repo_id, theme, cx))
                        } else {
                            None
                        })
                })),
        )
}

/// "3 days ago" / "2026-11-01" style label from an ISO timestamp.
fn short_date(iso: Option<&str>) -> String {
    let Some(iso) = iso else {
        return "updated unknown".to_string();
    };
    // HF returns `2026-12-21T10:11:12.000Z`; take the date part.
    match iso.split('T').next() {
        Some(date) if !date.is_empty() => format!("updated {date}"),
        _ => "updated unknown".to_string(),
    }
}

/// The expanded block of a selected repo: details + the GGUF download select.
fn download_options(
    this: &RootView,
    repo: &str,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let repo_owned = repo.to_string();
    let repo_href = repo_owned.clone();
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
        let choice = this.state.catalog_download_choice.clone();
        let key = choice.as_ref().map(|file| format!("{repo_owned}/{file}"));
        let download = key
            .as_ref()
            .and_then(|key| this.state.downloads.iter().find(|d| &d.key == key));
        v_flex()
            .relative()
            .gap(px(theme.space_3))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(theme.space_3))
                    // The file select.
                    .child(
                        div()
                            .id("catalog-file-select")
                            .role(Role::Button)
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
                                    .gap(px(theme.space_2))
                                    .child(file_format_badge(this, t))
                                    .child(select_label(this))
                                    .text_sm()
                                    .text_color(t.text_primary),
                            )
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.dispatch(crate::app::Message::ToggleCatalogFileMenu, cx);
                            })),
                    )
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
                            let file_for_button = choice.clone().unwrap_or_default();
                            Button::new("catalog-download")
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
                    }),
            )
            .children(
                this.state
                    .catalog_file_menu_open
                    .then(|| file_select_menu(this, theme, cx)),
            )
            .into_any_element()
    };
    let params = params_from_name(repo);
    let chosen = this
        .state
        .catalog_download_choice
        .as_ref()
        .and_then(|name| {
            this.state
                .catalog_files
                .iter()
                .find(|file| &file.name == name)
        });
    let download_size = chosen
        .and_then(|file| (file.size_bytes > 0).then_some(file.size_bytes))
        .map(|bytes| format!("{:.2} GB", bytes as f64 / 1_073_741_824.0))
        .unwrap_or_else(|| "size unknown".to_string());
    let engine = chosen
        .map(|file| super::root::engine_for_file(&file.name))
        .unwrap_or_else(|| "llama.cpp".to_string());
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
                                .child(repo.to_string()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_secondary)
                                .child("Hugging Face"),
                        ),
                )
                .child(
                    div()
                        .id("open-repo")
                        .role(Role::Button)
                        .cursor_pointer()
                        .rounded(px(theme.radius_interactive))
                        .px_2p5()
                        .py_1()
                        .text_xs()
                        .bg(t.surface_hover)
                        .text_color(t.text_secondary)
                        .child("Open on Hugging Face ↗")
                        .on_click(cx.listener(move |_, _event, _window, cx| {
                            cx.open_url(&format!("https://huggingface.co/{repo_href}"));
                        })),
                ),
        )
        .child(
            h_flex()
                .gap(px(theme.space_6))
                .child(detail("Parameters", params))
                .child(detail("Format", format_of(&engine)))
                .child(detail("Engines", engine))
                .child(detail("Download size", download_size)),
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

/// Format label for an engine: llama.cpp runs GGUF, MLX runs safetensors.
fn format_of(engine: &str) -> String {
    if engine == "MLX" {
        "Safetensors".to_string()
    } else {
        "GGUF".to_string()
    }
}

/// Best-effort parameter count from a repo/model name ("Qwen4-35B-A3B" -> "35B").
fn params_from_name(name: &str) -> String {
    let bytes = name.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        let suffix = bytes[i + 1];
        if !matches!(suffix, b'B' | b'b' | b'M' | b'm') || !bytes[i].is_ascii_digit() {
            continue;
        }
        let mut start = i;
        while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
            start -= 1;
        }
        if start > 0 && bytes[start - 1].is_ascii_alphanumeric() {
            continue;
        }
        let digits: String = bytes[start..=i].iter().map(|b| *b as char).collect();
        if !digits.is_empty() {
            return format!("{digits}{}", suffix.to_ascii_uppercase());
        }
    }
    "unknown".to_string()
}

/// Label of the file select: chosen file with its size.
fn select_label(this: &RootView) -> String {
    match &this.state.catalog_download_choice {
        Some(name) => {
            let size = this
                .state
                .catalog_files
                .iter()
                .find(|file| &file.name == name)
                .and_then(|file| (file.size_bytes > 0).then_some(file.size_bytes))
                .map(|bytes| format!("{:.2} GB", bytes as f64 / 1_073_741_824.0))
                .unwrap_or_else(|| "size unknown".to_string());
            format!("{name} · {size}")
        }
        None => "Choose a GGUF file…".to_string(),
    }
}

/// The opened file select: the option list expands INLINE under the select
/// (an absolutely positioned menu misdraws inside the scrolling results),
/// bounded to a small scrollable height.
fn file_select_menu(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    let selected = this.state.catalog_download_choice.clone();
    v_flex()
        .id("file-select-menu")
        .max_h(px(240.0))
        .overflow_y_scroll()
        .gap(px(2.0))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_1()
        .children(this.state.catalog_files.iter().map(|file| {
            let is_selected = selected.as_deref() == Some(file.name.as_str());
            let name = file.name.clone();
            let size = if file.size_bytes > 0 {
                format!("{:.2} GB", file.size_bytes as f64 / 1_073_741_824.0)
            } else {
                "size unknown".to_string()
            };
            div()
                .id(SharedString::from(format!("file-pick-{}", file.name)))
                .role(Role::Button)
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
                        .gap(px(theme.space_2))
                        .child(file_format_badge_for(&file.name, t))
                        .child(format!("{} · {size}", file.name)),
                )
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.dispatch(
                        crate::app::Message::SetCatalogDownloadChoice(name.clone()),
                        cx,
                    );
                }))
        }))
        .into_any_element()
}

/// Format badge for the currently chosen file in the download select.
fn file_format_badge(this: &RootView, t: crate::theme::ThemeColors) -> gpui::AnyElement {
    match &this.state.catalog_download_choice {
        Some(name) => file_format_badge_for(name, t),
        None => div().into_any_element(),
    }
}

/// GGUF badge (accent) or MLX badge (muted) by file extension.
fn file_format_badge_for(name: &str, t: crate::theme::ThemeColors) -> gpui::AnyElement {
    let (label, bg, color) = if name.ends_with(".gguf") {
        ("GGUF", t.accent, t.text_on_accent)
    } else if name.ends_with(".safetensors") {
        ("MLX", t.surface_hover, t.text_secondary)
    } else {
        ("FILE", t.surface_hover, t.text_secondary)
    };
    div()
        .rounded(px(4.0))
        .px_1p5()
        .py_0p5()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .bg(bg)
        .text_color(color)
        .child(label)
        .into_any_element()
}

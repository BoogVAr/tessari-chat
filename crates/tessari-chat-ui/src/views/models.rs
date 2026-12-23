//! Models view: the model page (current model, load/unload, context) with
//! downloaded and found-on-this-computer lists.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{h_flex, v_flex};

use crate::app::Message;

use super::RootView;

/// A model discovered on this machine.
#[derive(Debug, Clone)]
pub struct ModelListItem {
    /// Display name.
    pub name: String,
    /// Absolute path.
    pub path: String,
    /// Size in megabytes.
    pub size_mb: u64,
    /// Which program's layout it came from.
    pub source: &'static str,
}

/// Our own models directory counts as "downloaded", everything else is
/// "found on this computer".
const DOWNLOADED_SOURCE: &str = "tessari";

/// Memory placement presets offered by the models UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadPreset {
    /// GPU all layers, SSD spill allowed.
    Balanced,
    /// GPU + pinned RAM, no SSD paging.
    FullPerformance,
    /// Fewer threads, smaller context.
    LeaveRoom,
}

impl RootView {
    pub(super) fn load_model(&mut self, path: String, preset: LoadPreset, cx: &mut Context<Self>) {
        self.dispatch(Message::ModelLoadStarted(path.clone()), cx);
        let store = self.store.clone();
        let context_tokens = u64::from(effective_context_k(self, cx)) * 1024;
        cx.spawn(async move |this, cx| {
            let message = match store.load_model(path, preset, context_tokens).await {
                Ok(label) => Message::ModelLoadFinished(label),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            let window = store.context_window().await;
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::ContextWindow(window), cx)
            });
        })
        .detach();
    }

    pub(super) fn unload_model(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.unload_model().await {
                Ok(()) => Message::ModelUnloaded,
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }
}

/// Effective context size in thousands of tokens: a valid custom value from
/// the "Custom" input wins over the selected chip.
pub(super) fn effective_context_k(this: &RootView, cx: &gpui::App) -> u32 {
    let typed = this
        .context_custom
        .read(cx)
        .value()
        .trim()
        .parse::<u32>()
        .ok();
    typed.unwrap_or(this.context_k)
}

pub(super) fn models_panel(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let loading = this.state.loading_model.clone();
    let loaded = this.state.engine_label.is_some();
    let status = if this.state.streaming.is_some() {
        "Generating a reply"
    } else if loaded {
        "Idle"
    } else {
        "No model loaded"
    };
    let custom_valid = this
        .context_custom
        .read(cx)
        .value()
        .trim()
        .parse::<u32>()
        .is_ok();

    let mut panel = v_flex()
        .flex_1()
        .h_full()
        .p_6()
        .gap(px(theme.space_4))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_primary)
                .child("Model"),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(theme.space_3))
                .rounded(px(theme.radius_card))
                .bg(t.surface_raised)
                .border_1()
                .border_color(t.border)
                .px_4()
                .py_3()
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text_primary)
                                .child(
                                    this.state
                                        .engine_label
                                        .clone()
                                        .unwrap_or_else(|| "No model loaded".to_string()),
                                ),
                        )
                        .child(div().text_xs().text_color(t.text_secondary).child(status)),
                )
                .child(if loaded {
                    Button::new("unload-model")
                        .outline()
                        .label("\u{23fb} Unload")
                        .on_click(cx.listener(|this, _event, _window, cx| {
                            super::RootView::unload_model(this, cx);
                        }))
                        .into_any_element()
                } else {
                    div().into_any_element()
                }),
        )
        .child(
            h_flex()
                .gap(px(theme.space_2))
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child("Placement"),
                )
                .child(preset_button(
                    this,
                    "preset-balanced",
                    "Balanced",
                    LoadPreset::Balanced,
                    theme,
                    cx,
                ))
                .child(preset_button(
                    this,
                    "preset-full",
                    "Full performance",
                    LoadPreset::FullPerformance,
                    theme,
                    cx,
                ))
                .child(preset_button(
                    this,
                    "preset-room",
                    "Leave room",
                    LoadPreset::LeaveRoom,
                    theme,
                    cx,
                )),
        )
        .child(
            h_flex()
                .gap(px(theme.space_2))
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child("Context"),
                )
                .children([2_u32, 4, 8, 16, 32].into_iter().map(|k| {
                    let selected = !custom_valid && this.context_k == k;
                    context_chip(this, k, selected, theme, cx)
                }))
                .child(Input::new(&this.context_custom).w(px(110.0)))
                .child(
                    div()
                        .text_xs()
                        .text_color(if custom_valid {
                            t.text_secondary
                        } else {
                            t.error
                        })
                        .child("Custom (K tokens)"),
                ),
        )
        .child(
            Button::new("load-selected")
                .primary()
                .label("\u{25b6}\u{fe0f} Load selected model")
                .on_click(cx.listener(|this, _event, _window, cx| {
                    if this.state.loading_model.is_some() {
                        return;
                    }
                    if let Some(path) = this.selected_model_path.clone() {
                        super::RootView::load_model(this, path, this.preset, cx);
                    }
                })),
        );

    let (downloaded, found): (Vec<&ModelListItem>, Vec<&ModelListItem>) = this
        .state
        .models
        .iter()
        .partition(|model| model.source == DOWNLOADED_SOURCE);
    panel = panel
        .child(model_section_label("Downloaded", downloaded.len(), theme))
        .children(
            downloaded
                .iter()
                .map(|model| model_row(this, model, loading.as_deref(), theme, cx)),
        );
    panel = panel
        .child(model_section_label(
            "Found on this computer",
            found.len(),
            theme,
        ))
        .children(
            found
                .iter()
                .map(|model| model_row(this, model, loading.as_deref(), theme, cx)),
        );
    panel
}

fn model_section_label(
    title: &'static str,
    count: usize,
    theme: &crate::theme::Theme,
) -> impl IntoElement {
    let t = theme.colors;
    h_flex().items_center().gap(px(theme.space_2)).child(
        div()
            .text_xs()
            .text_color(t.text_secondary)
            .child(format!("{title} · {count}")),
    )
}

/// One selectable model row; clicking selects it for the Load button.
fn model_row(
    this: &RootView,
    model: &ModelListItem,
    loading: Option<&str>,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let is_loading = loading == Some(model.name.as_str());
    let selected = this.selected_model_path.as_deref() == Some(model.path.as_str());
    let size_gb = model.size_mb as f64 / 1024.0;
    let path = model.path.clone();
    let mut row = h_flex()
        .w_full()
        .items_center()
        .gap(px(theme.space_3))
        .rounded(px(theme.radius_card))
        .border_1()
        .px_4()
        .py_3()
        .bg(if selected {
            t.surface_hover
        } else {
            t.surface_raised
        })
        .border_color(if selected { t.accent } else { t.border })
        .child(
            v_flex()
                .flex_1()
                .gap(px(2.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_primary)
                        .child(model.name.clone()),
                )
                .child(div().text_xs().text_color(t.text_secondary).child(format!(
                    "{} · {:.1} GB · {}",
                    model.source, size_gb, model.path
                ))),
        );
    if is_loading {
        row = row.child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child("Loading…"),
        );
    }
    row.id(SharedString::from(format!("model-row-{}", model.path)))
        .role(Role::Button)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.selected_model_path = Some(path.clone());
            cx.notify();
        }))
}

fn context_chip(
    _this: &RootView,
    k: u32,
    selected: bool,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    div()
        .id(SharedString::from(format!("context-{k}k")))
        .role(Role::Button)
        .rounded(px(theme.radius_interactive))
        .px_2p5()
        .py_1()
        .cursor_pointer()
        .text_xs()
        .bg(if selected { t.accent } else { t.surface_raised })
        .text_color(if selected {
            t.text_on_accent
        } else {
            t.text_primary
        })
        .child(format!("{k}K"))
        .on_click(cx.listener(move |this, _event, window, cx| {
            this.context_k = k;
            // A chip choice overrides the custom input.
            this.context_custom
                .update(cx, |input, cx| input.set_value("", window, cx));
            cx.notify();
        }))
}

fn preset_button(
    this: &RootView,
    id: &'static str,
    label: &'static str,
    preset: LoadPreset,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let selected = this.preset == preset;
    div()
        .id(id)
        .role(Role::Button)
        .rounded(px(theme.radius_interactive))
        .px_3()
        .py_1p5()
        .cursor_pointer()
        .text_sm()
        .bg(if selected { t.accent } else { t.surface_raised })
        .text_color(if selected {
            t.text_on_accent
        } else {
            t.text_primary
        })
        .child(label)
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.preset = preset;
            cx.notify();
        }))
}

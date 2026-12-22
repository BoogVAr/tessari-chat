//! Models view: discovered models, placement presets, load actions.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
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
        let context_tokens = u64::from(self.context_k) * 1024;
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

pub(super) fn models_panel(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let loading = this.state.loading_model.clone();
    let panel = v_flex()
        .flex_1()
        .h_full()
        .p_6()
        .gap(px(theme.space_4))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child("Models on this computer"),
                )
                .child(
                    this.state
                        .engine_label
                        .as_ref()
                        .map(|label| {
                            h_flex()
                                .gap(px(theme.space_2))
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.text_secondary)
                                        .child(format!("Loaded: {label}")),
                                )
                                .child(
                                    Button::new("unload-model")
                                        .outline()
                                        .label("Unload")
                                        .on_click(cx.listener(|this, _event, _window, cx| {
                                            super::RootView::unload_model(this, cx);
                                        })),
                                )
                                .into_any_element()
                        })
                        .unwrap_or_else(|| {
                            div()
                                .text_xs()
                                .text_color(t.text_secondary)
                                .child("No model loaded")
                                .into_any_element()
                        }),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child("Pick a preset, then load — the model runs inside tessari-chat."),
        )
        .child(
            h_flex()
                .gap(px(theme.space_2))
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
                    let selected = this.context_k == k;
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
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            this.context_k = k;
                            cx.notify();
                        }))
                })),
        )
        .child(
            v_flex()
                .flex_1()
                .gap(px(theme.space_2))
                .overflow_hidden()
                .children(this.state.models.iter().map(|model| {
                    let is_loading = loading.as_deref() == Some(model.name.as_str());
                    let path = model.path.clone();
                    let size_gb = model.size_mb as f64 / 1024.0;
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
                                        .child(model.name.clone()),
                                )
                                .child(div().text_xs().text_color(t.text_secondary).child(
                                    format!(
                                        "{} · {:.1} GB · {}",
                                        model.source, size_gb, model.path
                                    ),
                                )),
                        )
                        .child(if is_loading {
                            div()
                                .text_xs()
                                .text_color(t.text_secondary)
                                .child("Loading…")
                                .into_any_element()
                        } else {
                            Button::new(SharedString::from(format!("load-{}", model.path)))
                                .primary()
                                .label("Load")
                                .on_click(cx.listener(move |this, _event, _window, cx| {
                                    super::RootView::load_model(
                                        this,
                                        path.clone(),
                                        this.preset,
                                        cx,
                                    );
                                }))
                                .into_any_element()
                        })
                })),
        );
    panel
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

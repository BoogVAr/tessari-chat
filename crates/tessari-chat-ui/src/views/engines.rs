//! Engines view: third-party runtimes with install state and the check /
//! install / update / remove actions.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{h_flex, v_flex, Disableable};

use super::models::model_section_label;
use super::RootView;

/// Engine row identity for the known third-party engines.
const LLAMACPP_ID: &str = "llama.cpp";
/// Engine family tag of remote endpoints in the registry.
const REMOTE_KIND: &str = "remote";

pub(super) fn engines_panel(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let remotes: Vec<&crate::app::EngineItem> = this
        .state
        .engines
        .iter()
        .filter(|engine| engine.kind == REMOTE_KIND)
        .collect();
    let busy = this.state.engine_busy;
    v_flex()
        .id("engines-scroll")
        .flex_1()
        .h_full()
        .overflow_y_scroll()
        .p_6()
        .gap(px(theme.space_4))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_primary)
                .child("Engines"),
        )
        .child(model_section_label(
            "Installed",
            this.state.engines.len() - remotes.len(),
            theme,
        ))
        .child(engine_card(this, theme, cx))
        .child(build_tag_list(this, theme, cx))
        .child(model_section_label("Remote", remotes.len(), theme))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(theme.space_2))
                .child(
                    Input::new(&this.remote_url_input)
                        .appearance(false)
                        .text_color(t.text_primary)
                        .flex_1(),
                )
                .child(
                    Input::new(&this.remote_model_input)
                        .appearance(false)
                        .text_color(t.text_primary)
                        .flex_1(),
                )
                .child(
                    Button::new("remote-add")
                        .primary()
                        .child(super::icon_lead("\u{ff0b}", "Add"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _event, _window, cx| {
                            super::RootView::save_remote_engine(this, cx);
                        })),
                ),
        )
        .children(remotes.into_iter().map(|engine| {
            let id = engine.id.clone();
            let remove_id = engine.id.clone();
            h_flex()
                .w_full()
                .items_center()
                .gap(px(theme.space_3))
                .rounded(px(theme.radius_card))
                .border_1()
                .border_color(t.border)
                .px_4()
                .py_3()
                .bg(t.surface_raised)
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text_primary)
                                .child(engine.id.replace('|', " · ")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_secondary)
                                .child(format!("{} · {}", engine.version, engine.install_path)),
                        ),
                )
                .child(
                    Button::new(gpui::SharedString::from(format!("remote-connect-{id}")))
                        .primary()
                        .child(super::icon_lead("\u{25c9}", "Connect"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            super::RootView::connect_remote_engine(this, id.clone(), cx);
                        })),
                )
                .child(
                    Button::new(gpui::SharedString::from(format!(
                        "remote-remove-{remove_id}"
                    )))
                    .outline()
                    .child(super::icon_lead("\u{23fb}", "Remove"))
                    .disabled(busy)
                    .on_click(cx.listener(
                        move |this, _event, _window, cx| {
                            super::RootView::remove_engine(this, remove_id.clone(), cx);
                        },
                    )),
                )
        }))
}

/// The visible build tags after a check: each row is a pinned version the
/// user can install exactly (no rolling "latest").
fn build_tag_list(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let busy = this.state.engine_busy;
    let installed_tag = this
        .state
        .engines
        .iter()
        .find(|engine| engine.id == LLAMACPP_ID)
        .map(|engine| engine.version.clone());
    v_flex().w_full().gap(px(theme.space_2)).children(
        this.state
            .engine_releases
            .iter()
            .take(5)
            .map(|(tag, size_mb)| {
                let is_installed = installed_tag.as_deref() == Some(tag.as_str());
                let install_tag = tag.clone();
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(theme.space_2))
                    .rounded(px(theme.radius_interactive))
                    .border_1()
                    .border_color(t.border)
                    .px_3()
                    .py_2()
                    .bg(t.surface_raised)
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(t.text_primary)
                            .child(format!("{tag} · {size_mb} MB")),
                    )
                    .child(
                        Button::new(gpui::SharedString::from(format!("build-install-{tag}")))
                            .primary()
                            .child(super::icon_lead(
                                "\u{2b07}",
                                if is_installed {
                                    "Reinstall"
                                } else {
                                    "Install this version"
                                },
                            ))
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                super::RootView::install_engine(this, install_tag.clone(), cx);
                            })),
                    )
            }),
    )
}

/// The known engine row: status, install path and the actions.
fn engine_card(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let installed = this
        .state
        .engines
        .iter()
        .find(|engine| engine.id == LLAMACPP_ID);
    let busy = this.state.engine_busy;
    let latest = this.state.engine_latest.clone();
    let update_available = match (&installed, &latest) {
        (Some(engine), Some(tag)) => engine.version != *tag,
        (None, Some(_)) => true,
        _ => false,
    };
    let status = match installed {
        Some(engine) => format!("Installed · {}", engine.version),
        None => "Not installed".to_string(),
    };
    let detail = installed.map_or_else(
        || "Prebuilt builds from ggml-org/llama.cpp".to_string(),
        |engine| engine.install_path.clone(),
    );
    let install_tag = latest.clone().unwrap_or_default();

    let mut actions = h_flex().gap(px(theme.space_2)).items_center().child(
        Button::new("engine-check")
            .outline()
            .child(super::icon_lead("\u{27f3}", "Check for updates"))
            .disabled(busy)
            .on_click(cx.listener(|this, _event, _window, cx| {
                super::RootView::check_engine_updates(this, cx);
            })),
    );
    if installed.is_none() {
        actions = actions.child(
            Button::new("engine-install")
                .primary()
                .child(super::icon_lead("\u{2b07}", "Install"))
                .disabled(busy)
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    super::RootView::install_engine(this, install_tag.clone(), cx);
                })),
        );
    }
    if update_available {
        let tag = latest.clone().unwrap_or_default();
        let label = match installed {
            Some(_) => format!("Update to {tag}"),
            None => format!("Install {tag}"),
        };
        actions = actions.child(
            Button::new("engine-update")
                .primary()
                .child(super::icon_lead("\u{2b07}", label))
                .disabled(busy)
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    super::RootView::install_engine(this, tag.clone(), cx);
                })),
        );
    }
    if let Some(engine) = installed {
        let id = engine.id.clone();
        actions = actions.child(
            Button::new("engine-remove")
                .outline()
                .child(super::icon_lead("\u{23fb}", "Remove"))
                .disabled(busy)
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    super::RootView::remove_engine(this, id.clone(), cx);
                })),
        );
    }

    h_flex()
        .w_full()
        .items_center()
        .gap(px(theme.space_3))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .px_4()
        .py_3()
        .bg(t.surface_raised)
        .child(
            v_flex()
                .flex_1()
                .gap(px(2.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_primary)
                        .child(status),
                )
                .child(div().text_xs().text_color(t.text_secondary).child(detail)),
        )
        .child(actions)
}

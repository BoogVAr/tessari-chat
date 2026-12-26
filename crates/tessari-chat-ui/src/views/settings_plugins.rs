//! Settings `Plugins` screen: real plugin list loaded from plugin registry.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::{h_flex, v_flex};

use crate::theme::Theme;
use crate::views::RootView;

use super::settings::{caption, section_card};

/// Renders the `Plugins` settings screen from live registry items.
pub(crate) fn plugins_screen(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let items = &this.plugin_items;
    let mut card = section_card("Installed plugins", theme)
        .child(
            div()
                .id("plugin-count-label")
                .debug_selector(|| "plugin-count-label".to_string())
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(t.text_primary)
                .child(format!("{} plugin(s) registered", items.len())),
        )
        .child(caption(
            "Registry folder records loaded from local storage.",
            theme,
        ))
        .child(
            h_flex().gap(px(theme.space_2)).child(
                div()
                    .id("plugins-refresh-btn")
                    .debug_selector(|| "plugins-refresh-btn".to_string())
                    .role(Role::Button)
                    .aria_label("Refresh plugins")
                    .cursor_pointer()
                    .rounded(px(theme.radius_interactive))
                    .border_1()
                    .border_color(t.border)
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(t.text_primary)
                    .child("Refresh")
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.refresh_plugins(cx);
                    })),
            ),
        );
    if items.is_empty() {
        card = card.child(
            div()
                .id("plugin-empty-state")
                .debug_selector(|| "plugin-empty-state".to_string())
                .text_sm()
                .text_color(t.text_secondary)
                .child("No plugins registered yet."),
        );
    } else {
        card = card.child(v_flex().w_full().gap(px(theme.space_2)).children(
            items.iter().enumerate().map(|(idx, item)| {
                let enabled_text = if item.enabled { "Enabled" } else { "Disabled" };
                div()
                    .id(SharedString::from(format!("plugin-row-{idx}")))
                    .debug_selector(move || format!("plugin-row-{idx}"))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .gap(px(theme.space_3))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_primary)
                                    .child(format!("{} ({})", item.name, item.origin)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_secondary)
                                    .child(enabled_text),
                            ),
                    )
            }),
        ));
    }
    card
}

impl RootView {
    /// Loads plugin registry items into view state from the store.
    pub(crate) fn refresh_plugins(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let items = store.load_plugins().await.unwrap_or_default();
            let _ = this.update(&mut *cx, |v, _cx| {
                v.plugin_items = items;
            });
        })
        .detach();
    }
}

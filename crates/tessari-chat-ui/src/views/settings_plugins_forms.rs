//! `Add plugin` tab forms for the three install methods and home-folder drop hint.

use gpui::{
    div, px, Context, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled,
};
use gpui_component::v_flex;

use crate::theme::Theme;
use crate::views::RootView;

use super::settings::{caption, section_card};
use super::settings_plugins_actions::PluginActionRequest;
use super::settings_plugins_widgets::{plugin_button, plugin_input};

/// Renders the `Add plugin` tab forms.
pub(crate) fn add_plugin_forms(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::Div {
    let t = theme.colors;
    v_flex()
        .w_full()
        .gap(px(theme.space_4))
        .child(
            div()
                .id("plugins-home-drop-hint")
                .debug_selector(|| "plugins-home-drop-hint".to_string())
                .text_sm()
                .text_color(t.text_primary)
                .child("Tip: you can also drop a plugin folder directly into the home plugins folder and click Scan on the Installed tab."),
        )
        .child(
            section_card("1. Install copy from folder", theme)
                .child(caption("Copies the folder into the home plugins directory.", theme))
                .child(plugin_input("plugins-install-folder-input", &this.plugin_folder_input, theme))
                .child(
                    plugin_button("plugins-install-folder-btn", "Install copy", theme)
                        .on_click(cx.listener(|this, _e, _w, cx| {
                            let path = this.plugin_folder_input.read(cx).value().trim().to_string();
                            this.run_plugin_action(PluginActionRequest::InstallFolder(path), cx);
                        })),
                ),
        )
        .child(
            section_card("2. Clone from Git repository", theme)
                .child(caption("Clones into the home plugins folder; git pull updates are supported.", theme))
                .child(plugin_input("plugins-git-url-input", &this.plugin_git_url_input, theme))
                .child(plugin_input("plugins-git-ref-input", &this.plugin_git_ref_input, theme))
                .child(
                    plugin_button("plugins-git-clone-btn", "Clone & install", theme)
                        .on_click(cx.listener(|this, _e, _w, cx| {
                            let url = this.plugin_git_url_input.read(cx).value().trim().to_string();
                            let rf = this.plugin_git_ref_input.read(cx).value().trim().to_string();
                            let reference = if rf.is_empty() { None } else { Some(rf) };
                            this.run_plugin_action(PluginActionRequest::InstallGit(url, reference), cx);
                        })),
                ),
        )
        .child(
            section_card("3. Link existing plugin folder (no copy)", theme)
                .child(caption("Links in place like a custom skill folder. Never modified by git pull.", theme))
                .child(plugin_input("plugins-external-folder-input", &this.plugin_external_input, theme))
                .child(
                    plugin_button("plugins-link-external-btn", "Link folder", theme)
                        .on_click(cx.listener(|this, _e, _w, cx| {
                            let path = this.plugin_external_input.read(cx).value().trim().to_string();
                            this.run_plugin_action(PluginActionRequest::LinkExternal(path), cx);
                        })),
                ),
        )
}

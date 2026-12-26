//! Small shared controls for the Plugins settings screens (`Theme` tokens, plain text labels).

use gpui::{
    div, px, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled,
};
use gpui_component::input::{Input, InputState};

use crate::theme::Theme;

/// Styled clickable text button with stable id and debug selector.
pub(crate) fn plugin_button(sel: &str, label: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let id_s = sel.to_string();
    let sel_s = sel.to_string();
    let label_s = label.to_string();
    div()
        .id(SharedString::from(id_s))
        .debug_selector(move || sel_s)
        .role(Role::Button)
        .aria_label(label_s.clone())
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .border_1()
        .border_color(theme.colors.border)
        .bg(theme.colors.surface_raised)
        .px_2p5()
        .py_1()
        .text_xs()
        .text_color(theme.colors.text_primary)
        .child(label_s)
}

/// Input widget wrapped in a stateful debug-selector container.
pub(crate) fn plugin_input(
    sel: &str,
    input: &gpui::Entity<InputState>,
    theme: &Theme,
) -> impl IntoElement {
    let id_s = sel.to_string();
    let sel_s = sel.to_string();
    div()
        .id(SharedString::from(id_s))
        .debug_selector(move || sel_s)
        .w_full()
        .min_w_0()
        .rounded(px(theme.radius_interactive))
        .border_1()
        .border_color(theme.colors.border)
        .px_2()
        .py_1()
        .child(
            Input::new(input)
                .appearance(false)
                .text_color(theme.colors.text_primary),
        )
}

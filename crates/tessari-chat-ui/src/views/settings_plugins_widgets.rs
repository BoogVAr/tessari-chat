//! Small shared controls for the Plugins settings screens (`Theme` tokens, plain text labels).

use gpui::{
    div, px, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled,
};
use gpui_component::input::{Input, InputState};

use crate::theme::Theme;

fn plugin_button_styled(
    sel: &str,
    label: &str,
    theme: &Theme,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    let id_s = sel.to_string();
    let sel_s = sel.to_string();
    let label_s = label.to_string();
    div()
        .id(SharedString::from(id_s))
        .debug_selector(move || sel_s)
        .role(Role::Button)
        .aria_label(label_s.clone())
        .cursor_pointer()
        .flex_none()
        .h(px(28.0))
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .rounded(px(theme.radius_interactive))
        .border_1()
        .border_color(theme.colors.border)
        .bg(if primary {
            theme.colors.surface_hover
        } else {
            theme.colors.surface_base
        })
        .px_2p5()
        .text_xs()
        .font_weight(if primary {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(theme.colors.text_primary)
        .child(label_s)
}

/// Styled action button with one shared box metric across all plugin screens.
pub(crate) fn plugin_button(sel: &str, label: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    plugin_button_styled(sel, label, theme, false)
}

/// Primary confirm button with identical box metrics and non-color BOLD emphasis.
pub(crate) fn plugin_primary_button(
    sel: &str,
    label: &str,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    plugin_button_styled(sel, label, theme, true)
}

/// Read-only selected folder row shown next to Choose folder controls.
pub(crate) fn plugin_selected_folder_row(
    sel: &str,
    selected: Option<&str>,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let text = match selected {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => "No folder selected".to_string(),
    };
    let color = if selected.is_some() {
        theme.colors.text_primary
    } else {
        theme.colors.text_secondary
    };
    div()
        .id(SharedString::from(sel.to_string()))
        .debug_selector({
            let sel_s = sel.to_string();
            move || sel_s
        })
        .w_full()
        .min_w_0()
        .h(px(28.0))
        .items_center()
        .rounded(px(theme.radius_interactive))
        .border_1()
        .border_color(theme.colors.border)
        .bg(theme.colors.surface_base)
        .px_2p5()
        .overflow_hidden()
        .child(
            div()
                .text_xs()
                .whitespace_nowrap()
                .text_color(color)
                .child(text),
        )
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

//! Shared page tab button matching the Server page tab strip (`R-009`).

use gpui::{
    div, px, FontWeight, InteractiveElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled,
};

use crate::theme::Theme;

pub(super) fn page_tab_label(label: &str) -> String {
    label.to_string()
}

pub(super) fn page_tab_style(
    selected: bool,
    theme: &Theme,
) -> (FontWeight, gpui::Hsla, gpui::Hsla) {
    let t = theme.colors;
    if selected {
        (FontWeight::BOLD, t.surface_hover, t.accent)
    } else {
        (FontWeight::NORMAL, t.surface_base, t.text_primary)
    }
}

pub(super) fn page_tab_button(
    id: &str,
    label: &str,
    selected: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let (weight, bg, fg) = page_tab_style(selected, theme);
    div()
        .id(SharedString::from(id.to_string()))
        .role(Role::Button)
        .aria_label(label.to_string())
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .px_3()
        .py_1p5()
        .text_sm()
        .font_weight(weight)
        .bg(bg)
        .text_color(fg)
        .child(page_tab_label(label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_tab_label_matches_server_plain_label_without_checkbox_markers() {
        assert_eq!(page_tab_label("Servers"), "Servers");
        assert_eq!(page_tab_label("Market"), "Market");
        assert!(!page_tab_label("Servers").contains('['));
    }

    #[test]
    fn page_tab_style_matches_server_tab_tokens_exactly_in_dark_and_light() {
        for theme in [Theme::dark(), Theme::light()] {
            let t = theme.colors;
            assert_eq!(
                page_tab_style(true, &theme),
                (FontWeight::BOLD, t.surface_hover, t.accent),
                "selected tab uses Server page BOLD + surface_hover + accent"
            );
            assert_eq!(
                page_tab_style(false, &theme),
                (FontWeight::NORMAL, t.surface_base, t.text_primary),
                "unselected tab uses Server page NORMAL + surface_base + text_primary"
            );
        }
    }
}

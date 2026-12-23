//! Small shared UI atoms (icon+label compositions per the icon rules:
//! flat, single-color, text-presentation glyphs, no emoji).

use gpui::{div, px, AnyElement, IntoElement, ParentElement, SharedString, Styled};
use gpui_component::h_flex;

/// A label with a leading icon glyph rendered ~1.5× the label size so the
/// icon reads clearly next to the text (user direction 2026-12-23).
pub fn icon_lead(icon: &'static str, label: impl Into<SharedString>) -> AnyElement {
    h_flex()
        .items_center()
        .gap(px(6.0))
        .child(div().text_xl().flex_none().child(icon))
        .child(label.into())
        .into_any_element()
}

/// A label with a trailing icon glyph (e.g. "Send ➤").
pub fn icon_trail(label: impl Into<SharedString>, icon: &'static str) -> AnyElement {
    h_flex()
        .items_center()
        .gap(px(6.0))
        .child(label.into())
        .child(div().text_xl().flex_none().child(icon))
        .into_any_element()
}

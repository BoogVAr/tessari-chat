//! Appearance settings screen: Chat text size block.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::h_flex;

use crate::app::Message;
use crate::app_settings::ChatFontSize;
use crate::theme::Theme;

use super::settings::{caption, section_card};
use super::RootView;

/// Renders the `Appearance` settings screen.
pub(crate) fn appearance_screen(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let current = this.state.app_settings.chat_font_size;
    section_card("Chat", theme)
        .child(caption("Text size", theme))
        .child(h_flex().gap(px(theme.space_2)).items_center().children(
            ChatFontSize::all().into_iter().map(|size| {
                let selected = current == size;
                let slug = size.slug();
                div()
                    .id(SharedString::from(format!("appearance-font-{slug}")))
                    .debug_selector(move || format!("appearance-font-{slug}"))
                    .role(Role::Button)
                    .aria_label(size.label())
                    .cursor_pointer()
                    .rounded(px(theme.radius_interactive))
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .border_1()
                    .border_color(if selected { t.accent } else { t.border })
                    .bg(if selected { t.accent } else { t.surface_raised })
                    .text_color(if selected {
                        t.text_on_accent
                    } else {
                        t.text_primary
                    })
                    .child(size.label())
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        let mut updated = this.state.app_settings.clone();
                        updated.chat_font_size = size;
                        this.dispatch(Message::AppSettingsChanged(updated), cx);
                    }))
            }),
        ))
        .child(div().text_xs().text_color(t.text_secondary).child(
            "Changes apply to message text in chats immediately and are saved in app settings.",
        ))
}

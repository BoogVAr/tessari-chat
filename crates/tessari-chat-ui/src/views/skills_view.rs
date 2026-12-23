//! Skills view: registry with Installed / System / Custom tabs, refresh and
//! import/register actions.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled,
};
use gpui_component::button::Button;
use gpui_component::{h_flex, v_flex};

use crate::app::{Message, SkillsTab};

use super::RootView;

/// The skills panel: tabs, actions and the filtered registry list.
pub(super) fn skills_panel(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let rows: Vec<_> = this
        .state
        .skills
        .iter()
        .filter(|skill| match tab_source(this.state.skills_tab) {
            Some(source) => skill.source == source,
            None => true,
        })
        .cloned()
        .collect();
    v_flex()
        .flex_1()
        .min_h_0()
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
                        .child("Skills"),
                )
                .child(
                    h_flex()
                        .gap(px(theme.space_2))
                        .child(
                            Button::new("refresh-skills")
                                .outline()
                                .child(super::icon_lead("\u{27f3}", "Refresh"))
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.refresh_skills(cx);
                                })),
                        )
                        .child(
                            Button::new("import-skill")
                                .outline()
                                .child(super::icon_lead("\u{2b07}", "Import…"))
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.import_skill(cx);
                                })),
                        )
                        .child(
                            Button::new("register-skill")
                                .outline()
                                .child(super::icon_lead("\u{29c9}", "Register folder…"))
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.register_custom_skill(cx);
                                })),
                        ),
                ),
        )
        .child(
            h_flex()
                .gap(px(theme.space_2))
                .child(tab_button(this, SkillsTab::All, "All", theme, cx))
                .child(tab_button(this, SkillsTab::Installed, "Installed", theme, cx))
                .child(tab_button(this, SkillsTab::System, "System", theme, cx))
                .child(tab_button(this, SkillsTab::Custom, "Custom", theme, cx)),
        )
        .child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child(
                    "Installed skills are picked up from the skills folder at launch or via Refresh. Custom skills register a folder that contains SKILL.md.",
                ),
        )
        .child(
            v_flex()
                .id("skills-list")
                .flex_1()
                .min_h_0()
                .gap(px(theme.space_2))
                .overflow_y_scroll()
                .children(rows.iter().map(|skill| {
                    let path = skill.path.clone();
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
                                    h_flex()
                                        .gap(px(theme.space_2))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(t.text_primary)
                                                .child(skill.name.clone()),
                                        )
                                        .child(source_badge(&skill.source, theme)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.text_secondary)
                                        .child(skill.description.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.text_secondary)
                                        .child(path),
                                ),
                        )
                })),
        )
}

fn tab_source(tab: SkillsTab) -> Option<&'static str> {
    match tab {
        SkillsTab::All => None,
        SkillsTab::Installed => Some("installed"),
        SkillsTab::System => Some("system"),
        SkillsTab::Custom => Some("custom"),
    }
}

fn tab_button(
    this: &RootView,
    tab: SkillsTab,
    label: &'static str,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let selected = this.state.skills_tab == tab;
    div()
        .id(label)
        .role(Role::Button)
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .px_3()
        .py_1p5()
        .text_sm()
        .bg(if selected { t.accent } else { t.surface_raised })
        .text_color(if selected {
            t.text_on_accent
        } else {
            t.text_primary
        })
        .child(label)
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.dispatch(Message::SelectSkillsTab(tab), cx);
        }))
}

fn source_badge(source: &str, theme: &crate::theme::Theme) -> impl IntoElement {
    let t = theme.colors;
    div()
        .rounded(px(4.0))
        .px_1p5()
        .py_0p5()
        .text_xs()
        .bg(t.surface_hover)
        .text_color(t.text_secondary)
        .child(source.to_string())
}

//! Inline question card above the chat composer for `ask_user_question` (B4).
//! Options show non-color selection markers (`[x]`/`[ ]`) plus semibold labels;
//! custom text inputs and accessible buttons provide full keyboard parity.

use gpui::{
    div, px, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::input::Input;
use gpui_component::{h_flex, v_flex};

use super::root::RootView;
use crate::theme::Theme;
use crate::Message;

pub(crate) fn render_user_question_card(
    view: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> Option<gpui::AnyElement> {
    let card = view.state.pending_user_question.as_ref()?;
    let t = theme.colors;

    let mut body = v_flex()
        .id("user-question-card")
        .role(Role::Dialog)
        .aria_label("Question from assistant")
        .w_full()
        .max_h(px(320.0))
        .track_scroll(&view.user_question_scroll)
        .on_scroll(
            |_: &gpui::ScrollEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                cx.stop_propagation();
            },
        )
        .overflow_y_scroll()
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_3()
        .gap(px(theme.space_2))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child("Question for you"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child("Answer or skip"),
                ),
        );

    for (qi, item) in card.prompt.questions.iter().enumerate() {
        let mut block = v_flex().w_full().gap(px(theme.space_1));
        if let Some(header) = item.header.as_deref().filter(|h| !h.trim().is_empty()) {
            block = block.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_secondary)
                    .child(header.to_string()),
            );
        }
        block = block.child(
            div()
                .text_sm()
                .text_color(t.text_primary)
                .child(item.question.clone()),
        );
        for option in &item.options {
            let selected = card
                .selected
                .get(qi)
                .is_some_and(|sel| sel.contains(&option.label));
            let label = option.label.clone();
            let mut row = h_flex()
                .id(SharedString::from(format!("uq-{qi}-opt-{label}")))
                .role(Role::Button)
                .aria_label(format!("Toggle option {label} for question {}", item.id))
                .w_full()
                .items_center()
                .gap(px(theme.space_2))
                .px(px(theme.space_2))
                .py_1()
                .rounded(px(theme.radius_interactive))
                .bg(if selected {
                    t.surface_base
                } else {
                    t.surface_raised
                })
                .cursor_pointer()
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_primary)
                        .child(if selected { "[x]" } else { "[ ]" }),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(t.text_primary)
                        .child(option.label.clone()),
                );
            if let Some(desc) = option
                .description
                .as_deref()
                .filter(|d| !d.trim().is_empty())
            {
                row = row.child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(desc.to_string()),
                );
            }
            block = block.child(row.on_click(cx.listener(move |this, _event, _window, cx| {
                this.dispatch(
                    Message::ToggleUserQuestionOption {
                        question: qi,
                        label: label.clone(),
                    },
                    cx,
                );
            })));
        }
        if let Some(input) = view.user_question_inputs.get(qi) {
            block = block.child(
                Input::new(input)
                    .appearance(true)
                    .aria_label(format!("Custom answer for question {}", item.id)),
            );
        }
        body = body.child(block);
    }

    if let Some(error) = card.error.as_deref().filter(|e| !e.is_empty()) {
        body = body.child(
            div()
                .text_xs()
                .text_color(t.error)
                .child(format!("Error: {error}")),
        );
    }

    body = body.child(
        h_flex()
            .w_full()
            .justify_end()
            .gap(px(theme.space_2))
            .child(
                div()
                    .id("uq-skip")
                    .role(Role::Button)
                    .aria_label("Skip all questions")
                    .cursor_pointer()
                    .px_3()
                    .py_1()
                    .rounded(px(theme.radius_interactive))
                    .border_1()
                    .border_color(t.border)
                    .text_xs()
                    .text_color(t.text_primary)
                    .child("Skip")
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.submit_user_question(true, cx);
                    })),
            )
            .child(
                div()
                    .id("uq-submit")
                    .role(Role::Button)
                    .aria_label("Submit answers")
                    .cursor_pointer()
                    .px_3()
                    .py_1()
                    .rounded(px(theme.radius_interactive))
                    .bg(t.accent)
                    .text_xs()
                    .text_color(t.text_on_accent)
                    .child("Submit answers")
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.submit_user_question(false, cx);
                    })),
            ),
    );

    Some(body.into_any_element())
}

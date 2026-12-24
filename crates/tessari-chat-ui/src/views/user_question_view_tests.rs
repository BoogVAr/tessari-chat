//! Headless GPUI window tests for the `ask_user_question` card submit/skip flow.

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::user_questions::{UserQuestionItem, UserQuestionOption, UserQuestionPrompt};
use crate::views::test_store::{sample_chat, FakeStore};

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn prompt() -> UserQuestionPrompt {
    UserQuestionPrompt {
        id: "uq-view-1".to_string(),
        questions: vec![
            UserQuestionItem {
                id: "mode".to_string(),
                question: "Pick mode".to_string(),
                header: Some("Mode".to_string()),
                options: vec![
                    UserQuestionOption {
                        label: "Fast".to_string(),
                        description: None,
                    },
                    UserQuestionOption {
                        label: "Safe".to_string(),
                        description: Some("Careful".to_string()),
                    },
                ],
                multi_select: false,
            },
            UserQuestionItem {
                id: "note".to_string(),
                question: "Extra note?".to_string(),
                header: None,
                options: Vec::new(),
                multi_select: false,
            },
        ],
    }
}

fn mount_view(
    cx: &mut TestAppContext,
) -> (Entity<RootView>, &mut VisualTestContext, Arc<FakeStore>) {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::with_chat_and_skills(sample_chat(1), Vec::new()));
    let store_in_view = store.clone();
    let (view, vtc) = cx.add_window_view(move |w, cx| RootView::new(store_in_view, w, cx));
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc, store)
}

#[gpui::test]
fn question_card_renders_and_submits_selected_and_custom_to_store(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount_view(cx);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::UserQuestionReceived(prompt()), cx)
    });
    draw_now(vtc);
    draw_now(vtc);
    assert!(view.read_with(vtc, |v, _| v.state.pending_user_question.is_some()));
    assert_eq!(view.read_with(vtc, |v, _| v.user_question_inputs.len()), 2);

    view.update(vtc, |v, cx| {
        v.dispatch(
            Message::ToggleUserQuestionOption {
                question: 0,
                label: "Safe".to_string(),
            },
            cx,
        );
    });
    let custom_input = view.read_with(vtc, |v, _| v.user_question_inputs[1].clone());
    vtc.update(|window, cx| {
        custom_input.update(cx, |i, icx| i.set_value("ship it", window, icx));
    });
    view.update(vtc, |v, cx| v.submit_user_question(false, cx));
    vtc.run_until_parked();
    draw_now(vtc);

    assert!(view.read_with(vtc, |v, _| v.state.pending_user_question.is_none()));
    let batches = store
        .resolved_questions
        .lock()
        .map(|b| b.clone())
        .unwrap_or_default();
    assert_eq!(
        batches.len(),
        1,
        "store bridge receives exactly one answer batch"
    );
    let batch = &batches[0];
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].id, "mode");
    assert_eq!(batch[0].selected, vec!["Safe".to_string()]);
    assert_eq!(batch[1].id, "note");
    assert_eq!(batch[1].custom.as_deref(), Some("ship it"));
}

#[gpui::test]
fn question_card_incomplete_shows_error_then_skip_delivers_skipped_batch(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount_view(cx);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::UserQuestionReceived(prompt()), cx)
    });
    draw_now(vtc);
    draw_now(vtc);

    view.update(vtc, |v, cx| v.submit_user_question(false, cx));
    draw_now(vtc);
    let card = view.read_with(vtc, |v, _| v.state.pending_user_question.clone());
    let card = card.expect("incomplete card stays open for user correction");
    assert_eq!(
        card.error.as_deref(),
        Some("Answer every question, or skip them.")
    );
    assert!(store
        .resolved_questions
        .lock()
        .map(|b| b.is_empty())
        .unwrap_or(false));

    view.update(vtc, |v, cx| v.submit_user_question(true, cx));
    vtc.run_until_parked();
    assert!(view.read_with(vtc, |v, _| v.state.pending_user_question.is_none()));
    let batches = store
        .resolved_questions
        .lock()
        .map(|b| b.clone())
        .unwrap_or_default();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].len(), 2);
    assert!(batches[0]
        .iter()
        .all(|a| a.selected.is_empty() && a.custom.is_none()));
}

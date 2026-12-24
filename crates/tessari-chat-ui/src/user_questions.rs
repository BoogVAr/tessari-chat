//! Pure state transitions for the `ask_user_question` inline card (Model-Update, framework-free).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserQuestionOption {
    pub label: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserQuestionItem {
    pub id: String,
    pub question: String,
    pub header: Option<String>,
    pub options: Vec<UserQuestionOption>,
    pub multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserQuestionPrompt {
    pub id: String,
    pub questions: Vec<UserQuestionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserQuestionAnswer {
    pub id: String,
    pub selected: Vec<String>,
    pub custom: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserQuestionCard {
    pub prompt: UserQuestionPrompt,
    pub selected: Vec<Vec<String>>,
    pub custom: Vec<String>,
    pub error: Option<String>,
}

pub fn new_card(prompt: UserQuestionPrompt) -> UserQuestionCard {
    let n = prompt.questions.len();
    UserQuestionCard {
        prompt,
        selected: vec![Vec::new(); n],
        custom: vec![String::new(); n],
        error: None,
    }
}

pub fn toggle_option(card: &mut UserQuestionCard, q_index: usize, label: &str) {
    let Some(question) = card.prompt.questions.get(q_index) else {
        return;
    };
    let multi = question.multi_select;
    let Some(selected) = card.selected.get_mut(q_index) else {
        return;
    };
    if multi {
        if let Some(at) = selected.iter().position(|item| item == label) {
            selected.remove(at);
        } else {
            selected.push(label.to_string());
        }
    } else {
        *selected = vec![label.to_string()];
    }
    card.error = None;
}

pub fn set_custom(card: &mut UserQuestionCard, q_index: usize, text: &str) {
    if let Some(slot) = card.custom.get_mut(q_index) {
        *slot = text.to_string();
        card.error = None;
    }
}

pub fn build_submission(card: &UserQuestionCard) -> Result<Vec<UserQuestionAnswer>, String> {
    let mut answers = Vec::with_capacity(card.prompt.questions.len());
    for (index, question) in card.prompt.questions.iter().enumerate() {
        let chosen = card.selected.get(index).map(Vec::as_slice).unwrap_or(&[]);
        let mut selected: Vec<String> = Vec::new();
        for label in chosen {
            if question.options.iter().any(|opt| &opt.label == label) && !selected.contains(label) {
                selected.push(label.clone());
            }
        }
        let raw_custom = card
            .custom
            .get(index)
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        let custom: Option<String> = if raw_custom.is_empty() {
            None
        } else {
            Some(raw_custom.chars().take(2000).collect())
        };
        if selected.is_empty() && custom.is_none() {
            return Err("Answer every question, or skip them.".to_string());
        }
        if !question.multi_select && selected.len() > 1 {
            return Err("Choose one answer for each question.".to_string());
        }
        answers.push(UserQuestionAnswer {
            id: question.id.clone(),
            selected,
            custom,
        });
    }
    Ok(answers)
}

pub fn skipped_answers(card: &UserQuestionCard) -> Vec<UserQuestionAnswer> {
    card.prompt
        .questions
        .iter()
        .map(|q| UserQuestionAnswer {
            id: q.id.clone(),
            selected: Vec::new(),
            custom: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppState, Message};

    fn prompt() -> UserQuestionPrompt {
        UserQuestionPrompt {
            id: "uq-test".to_string(),
            questions: vec![
                UserQuestionItem {
                    id: "q1".to_string(),
                    question: "Choose mode".to_string(),
                    header: Some("Mode".to_string()),
                    options: vec![
                        UserQuestionOption {
                            label: "A".to_string(),
                            description: None,
                        },
                        UserQuestionOption {
                            label: "B".to_string(),
                            description: Some("Second".to_string()),
                        },
                    ],
                    multi_select: false,
                },
                UserQuestionItem {
                    id: "q2".to_string(),
                    question: "Choose features".to_string(),
                    header: None,
                    options: vec![
                        UserQuestionOption {
                            label: "X".to_string(),
                            description: None,
                        },
                        UserQuestionOption {
                            label: "Y".to_string(),
                            description: None,
                        },
                    ],
                    multi_select: true,
                },
            ],
        }
    }

    #[test]
    fn question_card_single_and_multi_select_and_bounds() {
        let mut card = new_card(prompt());
        assert_eq!(card.selected.len(), 2);
        toggle_option(&mut card, 0, "A");
        assert_eq!(card.selected[0], vec!["A".to_string()]);
        toggle_option(&mut card, 0, "B");
        assert_eq!(
            card.selected[0],
            vec!["B".to_string()],
            "single-select replaces choice"
        );

        toggle_option(&mut card, 1, "X");
        toggle_option(&mut card, 1, "Y");
        assert_eq!(card.selected[1], vec!["X".to_string(), "Y".to_string()]);
        toggle_option(&mut card, 1, "X");
        assert_eq!(
            card.selected[1],
            vec!["Y".to_string()],
            "multi-select toggles label off"
        );

        toggle_option(&mut card, 99, "Z");
        set_custom(&mut card, 99, "ignored");
        assert_eq!(card.selected[0], vec!["B".to_string()]);
    }

    #[test]
    fn question_card_submission_validation_and_skips() {
        let mut card = new_card(prompt());
        assert_eq!(
            build_submission(&card).expect_err("unanswered refused"),
            "Answer every question, or skip them."
        );
        set_custom(&mut card, 0, "  custom answer  ");
        assert_eq!(
            build_submission(&card).expect_err("q2 still empty"),
            "Answer every question, or skip them."
        );
    }

    #[test]
    fn question_card_build_skips_and_single_multi_guard() {
        let mut card = new_card(prompt());
        toggle_option(&mut card, 0, "A");
        assert_eq!(
            build_submission(&card).expect_err("q2 still unanswered"),
            "Answer every question, or skip them."
        );
        set_custom(&mut card, 1, "  custom text  ");
        let answers = build_submission(&card).expect("both answered");
        assert_eq!(answers.len(), 2);
        assert_eq!(
            answers[0],
            UserQuestionAnswer {
                id: "q1".to_string(),
                selected: vec!["A".to_string()],
                custom: None
            }
        );
        assert_eq!(
            answers[1],
            UserQuestionAnswer {
                id: "q2".to_string(),
                selected: Vec::new(),
                custom: Some("custom text".to_string())
            }
        );

        card.selected[0] = vec!["A".to_string(), "B".to_string()];
        assert_eq!(
            build_submission(&card).expect_err("multi choice on single-select refused"),
            "Choose one answer for each question."
        );

        let skipped = skipped_answers(&card);
        assert_eq!(skipped.len(), 2);
        assert!(skipped
            .iter()
            .all(|a| a.selected.is_empty() && a.custom.is_none()));
    }

    #[test]
    fn app_state_user_question_transitions_and_reply_finish_clears() {
        let mut state = AppState::default();
        state.update(Message::UserQuestionReceived(prompt()));
        assert!(state.pending_user_question.is_some());
        state.update(Message::ToggleUserQuestionOption {
            question: 0,
            label: "A".to_string(),
        });
        state.update(Message::SetUserQuestionCustom {
            question: 1,
            text: "mine".to_string(),
        });
        {
            let card = state.pending_user_question.as_ref().expect("card open");
            assert_eq!(card.selected[0], vec!["A".to_string()]);
            assert_eq!(card.custom[1], "mine");
        }
        state.update(Message::UserQuestionValidationFailed("invalid".to_string()));
        assert_eq!(
            state
                .pending_user_question
                .as_ref()
                .and_then(|c| c.error.clone()),
            Some("invalid".to_string())
        );
        state.update(Message::ToggleUserQuestionOption {
            question: 0,
            label: "B".to_string(),
        });
        assert_eq!(
            state
                .pending_user_question
                .as_ref()
                .and_then(|c| c.error.clone()),
            None,
            "editing clears validation error"
        );

        state.update(Message::UserQuestionCleared);
        assert!(state.pending_user_question.is_none());

        state.update(Message::UserQuestionReceived(prompt()));
        state.update(Message::ReplyFinished);
        assert!(
            state.pending_user_question.is_none(),
            "ReplyFinished clears stale question card"
        );
    }
}

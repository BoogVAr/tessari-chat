//! Pure unit tests for `worktree_strategy` reducer and menu view model.

use tessari_chat_core::chats::ExecutionStrategy;

use crate::worktree_strategy::{
    chip_label, reduce_strategy, strategy_menu_items, StrategyEffect, StrategyMsg, StrategyUiState,
    CHECK_GLYPH, LOCAL_SUBTITLE, NON_GIT_REASON, WORKTREE_SUBTITLE,
};

#[test]
fn worktree_strategy_default_is_local_and_chip_label() {
    let s = StrategyUiState::default();
    assert_eq!(s.strategy, ExecutionStrategy::Local);
    assert_eq!(chip_label(&s), "Local dir");
    assert!(!s.pending);
    assert!(s.error.is_none());
    assert_eq!(s.worktree_dir, None);
}

#[test]
fn worktree_strategy_menu_items_subtitles_checks_and_reason() {
    assert_eq!(LOCAL_SUBTITLE, "Work directly in the project directory");
    assert_eq!(
        WORKTREE_SUBTITLE,
        "Work in an isolated Git worktree of this project"
    );
    assert_eq!(
        NON_GIT_REASON,
        "The current project is not a Git repository."
    );
    assert!(!CHECK_GLYPH.is_empty());

    let non_git = strategy_menu_items(ExecutionStrategy::Local, false);
    assert_eq!(non_git.len(), 2);
    assert_eq!(non_git[0].title, "Local");
    assert_eq!(non_git[0].subtitle, LOCAL_SUBTITLE);
    assert!(non_git[0].enabled);
    assert!(non_git[0].bold);
    assert_eq!(non_git[0].check_glyph, CHECK_GLYPH);
    assert_eq!(non_git[0].reason, None);

    assert_eq!(non_git[1].title, "Worktree");
    assert_eq!(non_git[1].subtitle, WORKTREE_SUBTITLE);
    assert!(!non_git[1].enabled);
    assert!(!non_git[1].bold);
    assert_eq!(non_git[1].check_glyph, "");
    assert_eq!(
        non_git[1].reason,
        Some("The current project is not a Git repository.")
    );

    let git_sel_wt = strategy_menu_items(ExecutionStrategy::Worktree, true);
    assert_eq!(git_sel_wt.len(), 2);
    assert!(git_sel_wt[1].enabled);
    assert!(git_sel_wt[1].bold);
    assert_eq!(git_sel_wt[1].check_glyph, CHECK_GLYPH);
    assert_eq!(git_sel_wt[1].reason, None);
    assert!(!git_sel_wt[0].bold);
    assert_eq!(git_sel_wt[0].check_glyph, "");
}

#[test]
fn worktree_strategy_non_git_select_worktree_ignored_zero_effects() {
    for flag in [Some(false), None] {
        let mut s = StrategyUiState {
            is_git: flag,
            ..Default::default()
        };
        s.strategy = ExecutionStrategy::Local;
        let eff = reduce_strategy(&mut s, StrategyMsg::SelectWorktree);
        assert!(eff.is_empty(), "non-git click must emit 0 effects: {eff:?}");
        assert_eq!(s.strategy, ExecutionStrategy::Local);
        assert!(!s.pending);
        assert_eq!(chip_label(&s), "Local dir");
    }
}

#[test]
fn worktree_strategy_git_select_emits_ensure_worktree_effect() {
    let mut s = StrategyUiState {
        is_git: Some(true),
        ..Default::default()
    };
    s.strategy = ExecutionStrategy::Local;
    let eff = reduce_strategy(&mut s, StrategyMsg::SelectWorktree);
    assert_eq!(eff, vec![StrategyEffect::EnsureWorktree]);
    assert!(s.pending);
    assert_eq!(s.strategy, ExecutionStrategy::Local);
    assert!(s.error.is_none());
}

#[test]
fn worktree_strategy_success_updates_strategy_and_effective_dir() {
    let mut s = StrategyUiState {
        is_git: Some(true),
        ..Default::default()
    };
    s.strategy = ExecutionStrategy::Local;
    let _ = reduce_strategy(&mut s, StrategyMsg::SelectWorktree);
    let eff = reduce_strategy(
        &mut s,
        StrategyMsg::WorktreeSucceeded {
            worktree_dir: "/tmp/wt-dir-1".to_string(),
        },
    );
    assert!(eff.is_empty());
    assert_eq!(s.strategy, ExecutionStrategy::Worktree);
    assert_eq!(s.worktree_dir.as_deref(), Some("/tmp/wt-dir-1"));
    assert!(!s.pending);
    assert_eq!(chip_label(&s), "Worktree");
}

#[test]
fn worktree_strategy_failure_preserves_prior_strategy_and_sets_error_text() {
    let mut s = StrategyUiState {
        is_git: Some(true),
        ..Default::default()
    };
    s.strategy = ExecutionStrategy::Local;
    let _ = reduce_strategy(&mut s, StrategyMsg::SelectWorktree);
    let eff = reduce_strategy(
        &mut s,
        StrategyMsg::WorktreeFailed {
            message: "worktree add refused".to_string(),
        },
    );
    assert!(eff.is_empty());
    assert_eq!(s.strategy, ExecutionStrategy::Local);
    assert!(!s.pending);
    let err = s.error.clone().unwrap_or_default();
    assert!(
        err.contains("worktree add refused"),
        "error names cause: {err}"
    );
    assert!(
        err.contains("Local") && (err.contains("try") || err.contains("retry")),
        "error gives next step: {err}"
    );
    assert_eq!(chip_label(&s), "Local dir");
}

#[test]
fn worktree_strategy_switch_back_local_updates_chip_keeps_worktree_dir() {
    let mut s = StrategyUiState {
        is_git: Some(true),
        ..Default::default()
    };
    s.strategy = ExecutionStrategy::Worktree;
    s.worktree_dir = Some("/tmp/wt-kept".to_string());
    let eff = reduce_strategy(&mut s, StrategyMsg::SelectLocal);
    assert_eq!(s.strategy, ExecutionStrategy::Local);
    assert_eq!(chip_label(&s), "Local dir");
    assert_eq!(s.worktree_dir.as_deref(), Some("/tmp/wt-kept"));
    assert_eq!(eff, vec![StrategyEffect::SetLocal]);
}

#[test]
fn worktree_strategy_source_guards_roles_tokens_and_no_fit_width() {
    let view_src = include_str!("views/worktree_strategy_view.rs");
    let pure_src = include_str!("worktree_strategy.rs");
    let test_store_src = include_str!("views/test_store.rs");
    assert_eq!(
        test_store_src.lines().count(),
        499,
        "test_store.rs must stay 499 lines untouched"
    );
    for token in [
        "Role::Button",
        "aria_label",
        "FontWeight::BOLD",
        "FontWeight::NORMAL",
        "composer-strategy-chip",
        "strategy-menu",
        "strategy-item-local",
        "strategy-item-worktree",
        "strategy-non-git-reason",
        "item.subtitle",
        "NON_GIT_REASON",
    ] {
        assert!(view_src.contains(token), "view source missing {token}");
    }
    assert!(pure_src.contains("\"The current project is not a Git repository.\""));
    let self_src = include_str!("worktree_strategy_tests.rs");
    for forbidden in [
        concat!(".w_", "fit("),
        concat!(".w_", "auto("),
        concat!("block", "_on"),
        concat!("#[allow", "("),
    ] {
        assert!(
            !view_src.contains(forbidden),
            "view source must not contain {forbidden}"
        );
    }
    for forbidden in [
        concat!(".unw", "rap("),
        concat!(".ex", "pect("),
        concat!("block", "_on"),
        concat!("#[allow", "("),
    ] {
        assert!(
            !pure_src.contains(forbidden) && !self_src.contains(forbidden),
            "pure or self source must not contain {forbidden}"
        );
    }
}

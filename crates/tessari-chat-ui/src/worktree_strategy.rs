//! Pure reducer and view model for the composer `Local` vs `Worktree` selector.

use tessari_chat_core::chats::ExecutionStrategy;

/// Subtitle shown under the `Local` option in the strategy dropdown.
pub const LOCAL_SUBTITLE: &str = "Work directly in the project directory";
/// Subtitle shown under the `Worktree` option in the strategy dropdown.
pub const WORKTREE_SUBTITLE: &str = "Work in an isolated Git worktree of this project";
/// Exact reason text shown when the chat project folder is not a Git repository.
pub const NON_GIT_REASON: &str = "The current project is not a Git repository.";
/// Check glyph marking the currently selected strategy (non-color channel).
pub const CHECK_GLYPH: &str = "\u{2713}";

/// Pure state of the composer strategy selector chip and its bridge lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrategyUiState {
    /// Active execution strategy (`Local` by default).
    pub strategy: ExecutionStrategy,
    /// Recorded worktree folder kept for reference even after switching to `Local`.
    pub worktree_dir: Option<String>,
    /// Whether a worktree ensure/create bridge call is in flight.
    pub pending: bool,
    /// Non-secret inline error text with a next step, when the last action failed.
    pub error: Option<String>,
    /// Whether the chat project folder is inside a Git work tree, if checked yet.
    pub is_git: Option<bool>,
}

impl Default for StrategyUiState {
    fn default() -> Self {
        Self {
            strategy: ExecutionStrategy::Local,
            worktree_dir: None,
            pending: false,
            error: None,
            is_git: None,
        }
    }
}

/// Intent messages applied by `reduce_strategy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrategyMsg {
    /// User chose `Local` (restores project folder and keeps recorded worktree dir).
    SelectLocal,
    /// User chose `Worktree` (allowed only when chat folder is a Git work tree).
    SelectWorktree,
    /// Bridge reported worktree ensured and binding persisted.
    WorktreeSucceeded {
        /// Persisted absolute worktree directory path.
        worktree_dir: String,
    },
    /// Bridge failed; prior strategy and composer draft must be preserved.
    WorktreeFailed {
        /// Non-secret error reason from the bridge.
        message: String,
    },
}

/// Side effects emitted for the view/store adapter to execute asynchronously.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrategyEffect {
    /// Persist `Local` strategy while keeping `worktree_dir` recorded.
    SetLocal,
    /// Ensure/create a worktree via the store bridge and persist `Worktree` on success.
    EnsureWorktree,
}

/// Applies one strategy intent and returns the bridge effects to run.
pub fn reduce_strategy(state: &mut StrategyUiState, msg: StrategyMsg) -> Vec<StrategyEffect> {
    match msg {
        StrategyMsg::SelectLocal => {
            state.strategy = ExecutionStrategy::Local;
            state.pending = false;
            state.error = None;
            vec![StrategyEffect::SetLocal]
        }
        StrategyMsg::SelectWorktree => {
            if state.pending || state.is_git != Some(true) {
                return Vec::new();
            }
            state.pending = true;
            state.error = None;
            vec![StrategyEffect::EnsureWorktree]
        }
        StrategyMsg::WorktreeSucceeded { worktree_dir } => {
            state.strategy = ExecutionStrategy::Worktree;
            state.worktree_dir = Some(worktree_dir);
            state.pending = false;
            state.error = None;
            Vec::new()
        }
        StrategyMsg::WorktreeFailed { message } => {
            let short: String = message.chars().take(200).collect();
            state.pending = false;
            state.error = Some(format!("{short} Switch to Local or try Worktree again."));
            Vec::new()
        }
    }
}

/// Compact non-color chip label for the current strategy state.
pub fn chip_label(state: &StrategyUiState) -> &'static str {
    if state.pending {
        return "Preparing...";
    }
    match state.strategy {
        ExecutionStrategy::Local => "Local dir",
        ExecutionStrategy::Worktree => "Worktree",
    }
}

/// One option row model in the strategy dropdown menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrategyMenuItem {
    /// Strategy selected by this row.
    pub strategy: ExecutionStrategy,
    /// Primary row title (`Local` or `Worktree`).
    pub title: &'static str,
    /// Descriptive subtitle under the title.
    pub subtitle: &'static str,
    /// Check glyph when selected, empty string otherwise.
    pub check_glyph: &'static str,
    /// Whether the title uses bold weight (non-color selection channel).
    pub bold: bool,
    /// Whether selecting the row is enabled (Worktree requires a Git project).
    pub enabled: bool,
    /// Non-color disabled reason text when not selectable.
    pub reason: Option<&'static str>,
    /// Whether a bridge operation for this strategy is currently pending.
    pub pending: bool,
}

/// Builds the two strategy menu rows for the given active strategy and Git eligibility.
pub fn strategy_menu_items(current: ExecutionStrategy, is_git: bool) -> Vec<StrategyMenuItem> {
    [
        (ExecutionStrategy::Local, "Local", LOCAL_SUBTITLE),
        (ExecutionStrategy::Worktree, "Worktree", WORKTREE_SUBTITLE),
    ]
    .into_iter()
    .map(|(strategy, title, subtitle)| {
        let selected = current == strategy;
        let enabled = match strategy {
            ExecutionStrategy::Local => true,
            ExecutionStrategy::Worktree => is_git,
        };
        let reason = if strategy == ExecutionStrategy::Worktree && !is_git {
            Some(NON_GIT_REASON)
        } else {
            None
        };
        StrategyMenuItem {
            strategy,
            title,
            subtitle,
            check_glyph: if selected { CHECK_GLYPH } else { "" },
            bold: selected,
            enabled,
            reason,
            pending: false,
        }
    })
    .collect()
}

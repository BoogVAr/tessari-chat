//! Pure per-turn working-directory plan for `Local` vs `Worktree` strategy (`WT3`).

use std::path::Path;

use tessari_chat_core::chats::ExecutionStrategy;

/// Non-secret refusal notice prefix when `Worktree` directory is missing/unusable.
pub(crate) const WORKTREE_UNAVAILABLE_NOTICE: &str =
    "Git worktree folder is unavailable for this chat";

/// Resolved per-turn working directory and whether to persist project default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TurnWorkingDirPlan {
    pub(crate) effective_dir: String,
    pub(crate) persist_project_default: bool,
}

/// Plans the effective working directory for one agent turn.
pub(crate) fn plan_turn_working_dir(
    chat_working_dir: Option<&str>,
    strategy: ExecutionStrategy,
    worktree_dir: Option<&str>,
    default_work_dir: &Path,
    worktree_exists_on_disk: bool,
) -> Result<TurnWorkingDirPlan, String> {
    match strategy {
        ExecutionStrategy::Local => {
            let base = chat_working_dir
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| default_work_dir.to_string_lossy().into_owned());
            let persist = chat_working_dir.is_none_or(|s| s.trim().is_empty());
            Ok(TurnWorkingDirPlan {
                effective_dir: base,
                persist_project_default: persist,
            })
        }
        ExecutionStrategy::Worktree => {
            let p = tessari_chat_core::chats::resolve_strategy_working_dir(
                chat_working_dir,
                strategy,
                worktree_dir,
            )
            .map_err(|_| {
                format!(
                    "{WORKTREE_UNAVAILABLE_NOTICE} (worktree directory not recorded). No project files were changed; switch to Local or select Worktree again."
                )
            })?;
            if !worktree_exists_on_disk {
                return Err(format!(
                    "{WORKTREE_UNAVAILABLE_NOTICE} on disk. No project files were changed; switch to Local or select Worktree again."
                ));
            }
            Ok(TurnWorkingDirPlan {
                effective_dir: p.to_string_lossy().into_owned(),
                persist_project_default: false,
            })
        }
    }
}

/// Whether `working_directory cd` updates the chat's stored project `working_dir`.
pub(crate) fn persists_tool_cd_to_project(strategy: ExecutionStrategy) -> bool {
    strategy == ExecutionStrategy::Local
}

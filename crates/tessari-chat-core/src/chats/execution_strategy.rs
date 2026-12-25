//! Per-chat execution strategy (`Local` project folder vs isolated Git `Worktree`).

use std::path::PathBuf;

/// Where a chat's agent turns run file and shell work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionStrategy {
    /// Work directly in the chat's project working directory.
    #[default]
    Local,
    /// Work in an isolated Git worktree checkout of the project.
    Worktree,
}

impl ExecutionStrategy {
    /// Stable snake_case token stored in `ChatEntity.execution_strategy`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Worktree => "worktree",
        }
    }

    /// Parses stored token; missing or unknown tokens fall back to `Local` for legacy rows.
    pub fn from_token(token: &str) -> Self {
        if token == Self::Worktree.as_str() {
            Self::Worktree
        } else {
            Self::Local
        }
    }

    /// True for the default `Local` strategy (used for `skip_serializing_if`).
    pub const fn is_local(self) -> bool {
        matches!(self, Self::Local)
    }
}

/// Refusal when an effective turn working directory cannot be resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StrategyRouteError {
    /// `Local` strategy chosen but chat has no project working directory.
    #[error("chat project working directory is not set")]
    ProjectDirMissing,
    /// `Worktree` strategy chosen but no worktree directory exists for the chat.
    #[error("git worktree directory is not created for this chat")]
    WorktreeDirMissing,
}

/// Resolves the effective turn working directory for a chat from its strategy binding.
///
/// Pure path resolution with no filesystem side effects; the caller verifies on-disk
/// existence before running tools so a missing worktree is never silently recreated.
pub fn resolve_strategy_working_dir(
    project_dir: Option<&str>,
    strategy: ExecutionStrategy,
    worktree_dir: Option<&str>,
) -> Result<PathBuf, StrategyRouteError> {
    match strategy {
        ExecutionStrategy::Local => project_dir
            .filter(|d| !d.trim().is_empty())
            .map(PathBuf::from)
            .ok_or(StrategyRouteError::ProjectDirMissing),
        ExecutionStrategy::Worktree => worktree_dir
            .filter(|d| !d.trim().is_empty())
            .map(PathBuf::from)
            .ok_or(StrategyRouteError::WorktreeDirMissing),
    }
}

//! Safe non-destructive Git worktree lifecycle service (`WT2`).

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tessari_chat_types::ChatId;

/// Maximum length of the slug portion after `tessari/chat-`.
pub const MAX_BRANCH_SLUG_LEN: usize = 64;

const BRANCH_PREFIX: &str = "tessari/chat-";
const GIT_CMD_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_CHECK_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ERR_CHARS: usize = 300;
const MAX_STDOUT_BYTES: usize = 1_048_576;

/// Typed, non-secret and bounded worktree service failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitWorktreeError {
    /// Target working directory is missing or outside a Git work tree.
    #[error("path is not inside a Git work tree: {path}")]
    NotGitRepository {
        /// Display path that failed the Git precheck.
        path: String,
    },
    /// Branch slug failed strict `[A-Za-z0-9._-]` safety validation.
    #[error("unsafe worktree branch slug: {reason}")]
    InvalidBranchSlug {
        /// Short static reason.
        reason: &'static str,
    },
    /// Worktree base or target directory failed containment rules.
    #[error("unsafe worktree target directory: {reason}")]
    UnsafeTargetPath {
        /// Short static reason.
        reason: &'static str,
    },
    /// Git subprocess exceeded its bounded timeout and was killed.
    #[error("git command timed out after {seconds} seconds")]
    Timeout {
        /// Timeout budget in seconds.
        seconds: u64,
    },
    /// Git subprocess failed with a non-zero exit status.
    #[error("git worktree command failed (exit {code}): {detail}")]
    CommandFailed {
        /// Exit code (`-1` when terminated by signal or spawn failure).
        code: i32,
        /// Bounded redacted detail.
        detail: String,
    },
    /// Branch is already registered for a different worktree path.
    #[error("branch is already registered at another worktree path: {path}")]
    BranchConflict {
        /// Registered path for the branch.
        path: String,
    },
    /// Git porcelain/stdout exceeded bounded output ceiling.
    #[error("git command output exceeded bounded ceiling")]
    OutputTooLarge,
}

/// Result of an idempotent `ensure_worktree` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktreeOutcome {
    /// Absolute canonical worktree directory path.
    pub dir: PathBuf,
    /// Full branch name (`tessari/chat-<slug>`) checked out in the worktree.
    pub branch: String,
    /// `true` when this call ran `git worktree add`, `false` when reused.
    pub created: bool,
}

/// Validates a branch slug under strict `[A-Za-z0-9._-]` and git ref rules.
pub fn sanitize_branch_slug(raw: &str) -> Result<String, GitWorktreeError> {
    if raw.is_empty() {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "empty slug",
        });
    }
    if raw.len() > MAX_BRANCH_SLUG_LEN {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "slug exceeds max length",
        });
    }
    if !raw.is_ascii() {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "non-ASCII characters",
        });
    }
    if raw.starts_with('-') {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "leading dash",
        });
    }
    if raw.starts_with('.') {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "leading dot",
        });
    }
    if raw.contains("..") {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "double dot sequence",
        });
    }
    if raw.ends_with(".lock") {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "reserved .lock suffix",
        });
    }
    if !raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        return Err(GitWorktreeError::InvalidBranchSlug {
            reason: "character outside allowed set",
        });
    }
    Ok(raw.to_string())
}

/// Deterministic safe branch name `tessari/chat-<slug>` for a chat id.
pub fn branch_name_for_chat(chat_id: ChatId) -> String {
    format!("{BRANCH_PREFIX}{chat_id}")
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn repo_folder_slug(main_root: &Path) -> String {
    let raw = main_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo")
        .to_ascii_lowercase();
    let mapped: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches('-');
    let cut: String = trimmed.chars().take(32).collect();
    if cut.is_empty() {
        "repo".to_string()
    } else {
        cut
    }
}

fn has_parent_dir(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

/// Computes a safe target worktree directory outside the main checkout.
pub fn worktree_target_dir(
    worktrees_root: &Path,
    main_checkout_root: &Path,
    chat_id: ChatId,
) -> Result<PathBuf, GitWorktreeError> {
    if !worktrees_root.is_absolute() || !main_checkout_root.is_absolute() {
        return Err(GitWorktreeError::UnsafeTargetPath {
            reason: "paths must be absolute",
        });
    }
    if has_parent_dir(worktrees_root) || has_parent_dir(main_checkout_root) {
        return Err(GitWorktreeError::UnsafeTargetPath {
            reason: "parent traversal forbidden",
        });
    }
    let norm_wt = lexical_normalize(worktrees_root);
    let norm_main = lexical_normalize(main_checkout_root);
    if norm_wt.starts_with(&norm_main) {
        return Err(GitWorktreeError::UnsafeTargetPath {
            reason: "worktrees root inside main checkout",
        });
    }
    let slug = repo_folder_slug(&norm_main);
    let target = lexical_normalize(&norm_wt.join(slug).join(chat_id.to_string()));
    if !target.starts_with(&norm_wt)
        || target.starts_with(&norm_main)
        || norm_main.starts_with(&target)
    {
        return Err(GitWorktreeError::UnsafeTargetPath {
            reason: "target escapes allowed base",
        });
    }
    Ok(target)
}

fn find_worktree_for_branch(porcelain: &str, full_branch: &str) -> Option<PathBuf> {
    for block in porcelain.split("\n\n") {
        let mut wt_path: Option<&str> = None;
        let mut branch_match = false;
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("worktree ") {
                wt_path = Some(rest);
            } else if let Some(br) = line.strip_prefix("branch ") {
                if br == full_branch {
                    branch_match = true;
                }
            }
        }
        if branch_match {
            if let Some(p) = wt_path {
                return Some(PathBuf::from(p));
            }
        }
    }
    None
}

fn redacted_bounded(text: &str) -> String {
    let mut out_words = Vec::new();
    for word in text.split_whitespace() {
        let mut replaced = None;
        if let Some(pos) = word.find('=') {
            let key = word[..pos].to_ascii_uppercase();
            if matches!(
                key.as_str(),
                "TOKEN" | "SECRET" | "PASSWORD" | "API_KEY" | "KEY" | "AUTH_TOKEN" | "ACCESS_TOKEN"
            ) {
                replaced = Some(format!("{}=****", &word[..pos]));
            }
        }
        out_words.push(replaced.unwrap_or_else(|| word.to_string()));
    }
    out_words
        .join(" ")
        .chars()
        .take(MAX_ERR_CHARS)
        .collect::<String>()
}

/// Async argument-array Git worktree service with bounded timeouts.
#[derive(Debug, Clone)]
pub struct GitWorktreeService {
    git_bin: PathBuf,
    worktrees_root: PathBuf,
}

impl GitWorktreeService {
    /// Creates a service using `git` from `PATH` and the given worktrees base root.
    pub fn new(worktrees_root: PathBuf) -> Self {
        Self::with_git_binary(worktrees_root, PathBuf::from("git"))
    }

    /// Creates a service with an explicit `git` binary path (used for spy-script tests).
    pub fn with_git_binary(worktrees_root: PathBuf, git_bin: PathBuf) -> Self {
        Self {
            git_bin,
            worktrees_root,
        }
    }

    /// Returns true when `dir` exists and lies inside a Git work tree.
    pub async fn is_git_work_tree(&self, dir: &Path) -> bool {
        self.find_repo_root(dir).await.is_ok()
    }

    async fn run_git(
        &self,
        cwd: Option<&Path>,
        args: &[&OsStr],
        timeout: Duration,
    ) -> Result<std::process::Output, GitWorktreeError> {
        let mut cmd = tokio::process::Command::new(&self.git_bin);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env_clear()
            .env("GIT_TERMINAL_PROMPT", "0");
        if let Some(pv) = std::env::var_os("PATH") {
            cmd.env("PATH", pv);
        }
        if let Some(hv) = std::env::var_os("HOME") {
            cmd.env("HOME", hv);
        }
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let out = tokio::time::timeout(timeout, cmd.output())
            .await
            .map_err(|_| GitWorktreeError::Timeout {
                seconds: timeout.as_secs(),
            })?
            .map_err(|e| GitWorktreeError::CommandFailed {
                code: -1,
                detail: redacted_bounded(&e.to_string()),
            })?;
        if out.stdout.len() > MAX_STDOUT_BYTES {
            return Err(GitWorktreeError::OutputTooLarge);
        }
        Ok(out)
    }

    async fn find_repo_root(&self, dir: &Path) -> Result<PathBuf, GitWorktreeError> {
        let not_git = || GitWorktreeError::NotGitRepository {
            path: dir.display().to_string(),
        };
        if !dir.is_dir() {
            return Err(not_git());
        }
        let out = self
            .run_git(
                Some(dir),
                &[OsStr::new("rev-parse"), OsStr::new("--show-toplevel")],
                GIT_CHECK_TIMEOUT,
            )
            .await?;
        if !out.status.success() {
            return Err(not_git());
        }
        let top = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if top.is_empty() {
            return Err(not_git());
        }
        std::fs::canonicalize(&top).map_err(|_| not_git())
    }

    /// Idempotently ensures an isolated worktree exists for `chat_id` from `chat_working_dir`.
    ///
    /// Refuses non-git directories BEFORE spawning `git worktree add`, never uses `--force`
    /// or `-B`, and never deletes branches or worktrees. Callers persist returned state.
    pub async fn ensure_worktree(
        &self,
        chat_id: ChatId,
        chat_working_dir: &Path,
    ) -> Result<GitWorktreeOutcome, GitWorktreeError> {
        // Non-git refusal runs BEFORE any mkdir or `worktree` subcommand (0 spawns of add).
        let main_root = self.find_repo_root(chat_working_dir).await?;
        // Lexical safety check BEFORE `create_dir_all` so unsafe roots create 0 directories.
        worktree_target_dir(&self.worktrees_root, &main_root, chat_id)?;
        tokio::fs::create_dir_all(&self.worktrees_root)
            .await
            .map_err(|e| GitWorktreeError::CommandFailed {
                code: -1,
                detail: redacted_bounded(&format!("create worktrees root: {e}")),
            })?;
        let canon_wt_root =
            self.worktrees_root
                .canonicalize()
                .map_err(|e| GitWorktreeError::CommandFailed {
                    code: -1,
                    detail: redacted_bounded(&format!("canonicalize worktrees root: {e}")),
                })?;
        let target_dir = worktree_target_dir(&canon_wt_root, &main_root, chat_id)?;

        let branch = branch_name_for_chat(chat_id);
        let full_ref = format!("refs/heads/{branch}");
        let list_out = self
            .run_git(
                Some(&main_root),
                &[
                    OsStr::new("worktree"),
                    OsStr::new("list"),
                    OsStr::new("--porcelain"),
                ],
                GIT_CHECK_TIMEOUT,
            )
            .await?;
        if !list_out.status.success() {
            return Err(GitWorktreeError::CommandFailed {
                code: list_out.status.code().unwrap_or(-1),
                detail: redacted_bounded(&String::from_utf8_lossy(&list_out.stderr)),
            });
        }
        let porcelain = String::from_utf8_lossy(&list_out.stdout);
        if let Some(existing) = find_worktree_for_branch(&porcelain, &full_ref) {
            let canon_existing = existing
                .canonicalize()
                .unwrap_or_else(|_| lexical_normalize(&existing));
            if canon_existing == target_dir && target_dir.is_dir() {
                return Ok(GitWorktreeOutcome {
                    dir: target_dir,
                    branch,
                    created: false,
                });
            }
            return Err(GitWorktreeError::BranchConflict {
                path: existing.display().to_string(),
            });
        }

        let add_out = self
            .run_git(
                Some(&main_root),
                &[
                    OsStr::new("worktree"),
                    OsStr::new("add"),
                    target_dir.as_os_str(),
                    OsStr::new("-b"),
                    OsStr::new(branch.as_str()),
                ],
                GIT_CMD_TIMEOUT,
            )
            .await?;
        if !add_out.status.success() {
            return Err(GitWorktreeError::CommandFailed {
                code: add_out.status.code().unwrap_or(-1),
                detail: redacted_bounded(&String::from_utf8_lossy(&add_out.stderr)),
            });
        }
        if !target_dir.is_dir() {
            return Err(GitWorktreeError::CommandFailed {
                code: -1,
                detail: "git reported success but worktree directory missing".to_string(),
            });
        }
        Ok(GitWorktreeOutcome {
            dir: target_dir,
            branch,
            created: true,
        })
    }
}

#[cfg(test)]
#[path = "git_worktree_tests.rs"]
mod git_worktree_tests;

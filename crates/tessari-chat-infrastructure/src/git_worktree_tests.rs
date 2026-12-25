//! Integration and unit tests for `git_worktree` (`WT2`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use tessari_chat_types::ChatId;

use super::{
    branch_name_for_chat, sanitize_branch_slug, worktree_target_dir, GitWorktreeError,
    GitWorktreeService, MAX_BRANCH_SLUG_LEN,
};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("tessari-wt2-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap_or_else(|e| panic!("create temp dir failed: {e}"));
        let canon =
            fs::canonicalize(&p).unwrap_or_else(|e| panic!("canonicalize temp dir failed: {e}"));
        Self(canon)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn real_git() -> PathBuf {
    let path_env = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_env) {
        let cand = dir.join("git");
        if cand.is_file() {
            return cand;
        }
    }
    PathBuf::from("git")
}

fn git_capture(repo: &Path, args: &[&str]) -> String {
    let out = Command::new(real_git())
        .current_dir(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap_or_else(|e| panic!("git spawn failed: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_fixture_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap_or_else(|e| panic!("mkdir repo failed: {e}"));
    git_capture(repo, &["init"]);
    fs::write(repo.join("file.txt"), "baseline\n")
        .unwrap_or_else(|e| panic!("write fixture file failed: {e}"));
    git_capture(repo, &["add", "file.txt"]);
    git_capture(
        repo,
        &[
            "-c",
            "user.name=WT2 Fixture",
            "-c",
            "user.email=wt2-fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "init",
        ],
    );
}

fn write_spy_script(dir: &Path, body: &str) -> PathBuf {
    let script = dir.join("spy-git.sh");
    fs::write(&script, body).unwrap_or_else(|e| panic!("write spy failed: {e}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("chmod spy failed: {e}"));
    }
    script
}

#[test]
fn wt2_branch_slug_sanitizes_and_rejects_hostile_inputs() {
    let ok = sanitize_branch_slug("abc-123._-XYZ");
    assert_eq!(ok, Ok("abc-123._-XYZ".to_string()));
    for bad in [
        "",
        "-lead",
        "../escape",
        "a..b",
        "a/b",
        "a; touch marker",
        "a b",
        ".dot",
        "a.lock",
        "a$b",
        "a`b`",
    ] {
        assert!(
            sanitize_branch_slug(bad).is_err(),
            "hostile slug must be refused: {bad:?}"
        );
    }
    let too_long = "a".repeat(MAX_BRANCH_SLUG_LEN + 1);
    assert!(sanitize_branch_slug(&too_long).is_err());

    let chat_id = ChatId::new();
    let b = branch_name_for_chat(chat_id);
    assert!(b.starts_with("tessari/chat-"));
    assert!(sanitize_branch_slug(&b["tessari/chat-".len()..]).is_ok());
}

#[test]
fn wt2_worktree_target_dir_outside_main_and_no_parent_traversal() {
    let tmp = TempDirGuard::new("pure-dir");
    let main = tmp.0.join("repo");
    let wt_root = tmp.0.join("wt-root");
    fs::create_dir_all(&main).unwrap_or_else(|e| panic!("mkdir main: {e}"));
    let chat_id = ChatId::new();

    let ok = worktree_target_dir(&wt_root, &main, chat_id)
        .unwrap_or_else(|e| panic!("safe target dir should succeed: {e}"));
    assert!(ok.starts_with(&wt_root));
    assert!(!ok.starts_with(&main));

    assert!(worktree_target_dir(&main.join("nested-wt"), &main, chat_id).is_err());
    assert!(worktree_target_dir(&tmp.0.join("a/../b"), &main, chat_id).is_err());
    assert!(worktree_target_dir(Path::new("relative-root"), &main, chat_id).is_err());
    assert!(worktree_target_dir(&wt_root, Path::new("relative-main"), chat_id).is_err());
}

#[test]
fn wt2_porcelain_parser_finds_exact_branch_and_ignores_detached() {
    let porcelain = "worktree /repo/main\nHEAD 1111111111111111111111111111111111111111\nbranch refs/heads/main\n\nworktree /tmp/wt dir\nHEAD 2222222222222222222222222222222222222222\nbranch refs/heads/tessari/chat-abc\n\ndetached-block\nworktree /tmp/det\nHEAD 3333333333333333333333333333333333333333\ndetached\n";
    let found = super::find_worktree_for_branch(porcelain, "refs/heads/tessari/chat-abc");
    assert_eq!(found, Some(PathBuf::from("/tmp/wt dir")));
    assert_eq!(
        super::find_worktree_for_branch(porcelain, "refs/heads/missing"),
        None
    );
    assert_eq!(
        super::find_worktree_for_branch(porcelain, "tessari/chat-abc"),
        None
    );
}

#[tokio::test]
async fn wt2_git_repo_creates_worktree_and_is_idempotent_without_touching_main() {
    let tmp = TempDirGuard::new("repo");
    let main = tmp.0.join("repo");
    let wt_root = tmp.0.join("worktrees-root");
    init_fixture_repo(&main);

    let head_before = git_capture(&main, &["rev-parse", "HEAD"]);
    let branch_before = git_capture(&main, &["symbolic-ref", "--short", "HEAD"]);
    assert_eq!(git_capture(&main, &["status", "--porcelain"]), "");

    let sub = main.join("sub");
    fs::create_dir_all(&sub).unwrap_or_else(|e| panic!("mkdir sub failed: {e}"));

    let svc = GitWorktreeService::new(wt_root.clone());
    assert!(
        svc.is_git_work_tree(&sub).await,
        "subdir inside git repo is eligible"
    );

    let chat_id = ChatId::new();
    let out1 = svc
        .ensure_worktree(chat_id, &sub)
        .await
        .unwrap_or_else(|e| panic!("first ensure failed: {e}"));
    assert!(out1.created, "first ensure creates worktree");
    assert!(out1.dir.is_dir(), "worktree dir exists on disk");
    assert!(
        out1.dir.join("file.txt").is_file(),
        "worktree has repo files"
    );
    assert_eq!(
        git_capture(&out1.dir, &["symbolic-ref", "--short", "HEAD"]),
        out1.branch
    );
    assert_eq!(out1.branch, branch_name_for_chat(chat_id));
    assert!(
        out1.dir.starts_with(&wt_root),
        "worktree placed under worktrees_root"
    );
    assert!(
        !out1.dir.starts_with(&main),
        "worktree outside main checkout"
    );

    assert_eq!(
        git_capture(&main, &["rev-parse", "HEAD"]),
        head_before,
        "main HEAD unchanged"
    );
    assert_eq!(
        git_capture(&main, &["symbolic-ref", "--short", "HEAD"]),
        branch_before
    );
    assert_eq!(
        git_capture(&main, &["status", "--porcelain"]),
        "",
        "main checkout stays clean"
    );

    let out2 = svc
        .ensure_worktree(chat_id, &main)
        .await
        .unwrap_or_else(|e| panic!("second ensure failed: {e}"));
    assert!(
        !out2.created,
        "repeated ensure reuses existing worktree without add"
    );
    assert_eq!(out2.dir, out1.dir);
    assert_eq!(out2.branch, out1.branch);
}

#[tokio::test]
async fn wt2_non_git_dir_refuses_before_any_worktree_add_spawn() {
    let tmp = TempDirGuard::new("nongit");
    let plain = tmp.0.join("plain");
    fs::create_dir_all(&plain).unwrap_or_else(|e| panic!("mkdir plain failed: {e}"));
    let log_path = tmp.0.join("spy.log");
    let real = real_git();
    let spy_body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
        log_path.display(),
        real.display()
    );
    let spy = write_spy_script(&tmp.0, &spy_body);

    let svc = GitWorktreeService::with_git_binary(tmp.0.join("wt-root"), spy);
    let res = svc.ensure_worktree(ChatId::new(), &plain).await;
    match res {
        Err(GitWorktreeError::NotGitRepository { .. }) => {}
        other => panic!("expected NotGitRepository refusal, got {other:?}"),
    }
    let log = fs::read_to_string(&log_path)
        .unwrap_or_else(|e| panic!("spy log must exist (spy invoked): {e}"));
    assert!(
        log.contains("rev-parse"),
        "spy was exercised for rev-parse precheck: {log}"
    );
    assert!(
        !log.contains("worktree"),
        "0 worktree git invocations on non-git dir: {log}"
    );
    assert!(!svc.is_git_work_tree(&plain).await);
}

#[tokio::test]
async fn wt2_unsafe_worktrees_root_inside_repo_refused_without_creating_any_dir() {
    let tmp = TempDirGuard::new("unsafe-root");
    let main = tmp.0.join("repo");
    init_fixture_repo(&main);
    let unsafe_root = main.join(".nested-wt-root");

    let svc = GitWorktreeService::new(unsafe_root.clone());
    let res = svc.ensure_worktree(ChatId::new(), &main).await;
    match res {
        Err(GitWorktreeError::UnsafeTargetPath { .. }) => {}
        other => panic!("expected UnsafeTargetPath error, got {other:?}"),
    }
    assert!(!unsafe_root.exists(), "0 dirs created inside main repo");
    assert_eq!(
        git_capture(&main, &["status", "--porcelain"]),
        "",
        "main checkout clean"
    );
}

#[tokio::test]
async fn wt2_git_add_failure_returns_bounded_redacted_error_and_leaves_main_clean() {
    let tmp = TempDirGuard::new("add-fail");
    let main = tmp.0.join("repo");
    let wt_root = tmp.0.join("wt-root");
    init_fixture_repo(&main);
    let head_before = git_capture(&main, &["rev-parse", "HEAD"]);

    let log_path = tmp.0.join("spy.log");
    let real = real_git();
    let long_a = "A".repeat(4000);
    let spy_body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nif [ \"$1\" = \"worktree\" ] && [ \"$2\" = \"add\" ]; then\n  echo 'fatal: simulated TOKEN=supersecretvalue {}' >&2\n  exit 9\nfi\nexec '{}' \"$@\"\n",
        log_path.display(),
        long_a,
        real.display()
    );
    let spy = write_spy_script(&tmp.0, &spy_body);

    let svc = GitWorktreeService::with_git_binary(wt_root.clone(), spy);
    let res = svc.ensure_worktree(ChatId::new(), &main).await;
    let err = match res {
        Err(GitWorktreeError::CommandFailed { code, detail }) => (code, detail),
        other => panic!("expected CommandFailed from spy add, got {other:?}"),
    };
    assert_eq!(err.0, 9, "exit code from failing worktree add preserved");
    assert!(
        err.1.chars().count() <= 300,
        "error detail bounded to 300 chars, got {}",
        err.1.chars().count()
    );
    assert!(
        !err.1.contains("supersecretvalue"),
        "secret assignment in stderr must be redacted before returning"
    );
    let log = fs::read_to_string(&log_path).unwrap_or_else(|e| panic!("read spy log: {e}"));
    assert!(
        log.contains("worktree add"),
        "control arm: spy DID intercept worktree add once"
    );
    assert_eq!(git_capture(&main, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(git_capture(&main, &["status", "--porcelain"]), "");
    let entries = fs::read_dir(&wt_root).map(|rd| rd.count()).unwrap_or(0);
    assert_eq!(
        entries, 0,
        "no half-created worktree dirs left under worktrees root"
    );
}

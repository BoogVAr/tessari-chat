//! Bounded, shell-free git subprocess wrapper for plugin clones and pulls.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

/// Strips `user:pass@` or `token@` userinfo from URLs in git output strings.
pub(crate) fn redact_url_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(scheme_pos) = rest.find("://") {
        let after_scheme = scheme_pos + 3;
        out.push_str(&rest[..after_scheme]);
        let tail = &rest[after_scheme..];
        let at_rel = tail.find('@');
        let slash_rel = tail.find(['/', ' ', '\n', '\r']);
        let cred_at = match (at_rel, slash_rel) {
            (Some(at), Some(sl)) if at < sl => Some(at),
            (Some(at), None) => Some(at),
            _ => None,
        };
        match cred_at {
            Some(at) => {
                out.push_str("***@");
                rest = &tail[at + 1..];
            }
            None => {
                out.push_str(tail);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

fn clean_ref(reference: Option<&str>) -> Result<Option<&str>, String> {
    match reference.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => {
            if r.starts_with('-') || r.chars().any(|c| c.is_control()) {
                return Err(format!(
                    "invalid git ref (dash prefix or control char): {r}"
                ));
            }
            Ok(Some(r))
        }
        None => Ok(None),
    }
}

async fn run_git(extra_args: &[String]) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args([
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "core.hooksPath=/dev/null",
    ])
    .args(extra_args)
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("LC_ALL", "C")
    .kill_on_drop(true)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let child = cmd
        .spawn()
        .map_err(|e| format!("failed to start git: {e}"))?;
    match tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()).await {
        Ok(Ok(out)) => {
            if out.status.success() {
                return Ok(());
            }
            let stderr = String::from_utf8_lossy(&out.stderr);
            let tail: String = stderr
                .chars()
                .rev()
                .take(1200)
                .collect::<Vec<char>>()
                .into_iter()
                .rev()
                .collect();
            let msg = redact_url_userinfo(tail.trim());
            let code = out
                .status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "signal".to_string());
            Err(format!("git failed (exit {code}): {msg}"))
        }
        Ok(Err(e)) => Err(format!("git process error: {e}")),
        Err(_) => Err("git command timed out after 120 seconds".to_string()),
    }
}

/// Clones `url` into `dest` with safe argv flags, `--` separator and disabled hooks.
pub(crate) async fn git_clone(
    url: &str,
    reference: Option<&str>,
    dest: &Path,
) -> Result<(), String> {
    let u = url.trim();
    if u.is_empty() || u.starts_with('-') {
        return Err("git URL must be non-empty and must not start with '-'".to_string());
    }
    let dest_s = dest.to_string_lossy().into_owned();
    if dest_s.starts_with('-') {
        return Err("git destination path must not start with '-'".to_string());
    }
    let mut args: Vec<String> = vec!["clone".to_string()];
    if let Some(r) = clean_ref(reference)? {
        args.push("--branch".to_string());
        args.push(r.to_string());
    }
    args.push("--".to_string());
    args.push(u.to_string());
    args.push(dest_s);
    run_git(&args).await
}

/// Runs `git pull --ff-only` inside `repo_root` with safe flags (never merges/rebases automatically).
pub(crate) async fn git_pull(repo_root: &Path) -> Result<(), String> {
    let dir_s = repo_root.to_string_lossy().into_owned();
    let args = vec![
        "-C".to_string(),
        dir_s,
        "pull".to_string(),
        "--ff-only".to_string(),
    ];
    run_git(&args).await
}

//! Opt-in trusted external command hooks: generic parser and bounded runner.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::time::Duration;

use regex::{Regex, RegexBuilder};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::super::expand_plugin_vars;
use super::model::{HookEvent, HookFailurePolicy};

const MAX_CMD_HOOKS_PER_PLUGIN: usize = 64;
const MAX_STDIN_BYTES: usize = 262_144;
const MAX_STDOUT_BYTES_U64: u64 = 1_048_576;
const MAX_STDERR_BYTES_U64: u64 = 65_536;
const MAX_STDOUT_BYTES: usize = 1_048_576;
const MAX_STDERR_BYTES: usize = 65_536;
const MAX_EXIT2_REASON_CHARS: usize = 2_000;

#[derive(Debug, Clone)]
pub struct CommandHookEntry {
    pub key: String,
    pub event: HookEvent,
    pub matcher: Option<Regex>,
    pub command: String,
    pub args: Option<Vec<String>>,
    pub timeout_secs: u64,
    pub on_failure: HookFailurePolicy,
    pub runnable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandHookResult {
    pub deny_reason: Option<String>,
    pub context_notes: Vec<String>,
    pub system_message: Option<String>,
    pub continue_false: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub error: Option<String>,
}

fn build_entry_matcher(pattern: &str) -> Result<Regex, String> {
    if pattern.chars().count() > 512 {
        return Err("matcher exceeds 512 chars".to_string());
    }
    RegexBuilder::new(&format!("^(?:{pattern})$"))
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .map_err(|e| format!("invalid matcher regex: {e}"))
}

fn command_hooks_map(raw: &Value) -> Option<&serde_json::Map<String, Value>> {
    match raw {
        Value::Object(o) => {
            if let Some(h) = o.get("hooks").and_then(Value::as_object) {
                Some(h)
            } else {
                Some(o)
            }
        }
        _ => None,
    }
}

pub fn parse_command_hooks_value(
    raw: &Value,
    plugin_root: &Path,
    data_dir: &Path,
) -> (Vec<CommandHookEntry>, usize, Vec<String>) {
    let mut entries = Vec::new();
    let mut unsupported = 0usize;
    let mut warnings = Vec::new();
    let Some(map) = command_hooks_map(raw) else {
        warnings.push("command hooks JSON must be an object".to_string());
        return (entries, unsupported, warnings);
    };
    let root_s = plugin_root.to_string_lossy();
    let data_s = data_dir.to_string_lossy();

    for (ev_name, groups_val) in map {
        let ev = HookEvent::parse(ev_name);
        let mut counter = 0usize;
        let Some(groups) = groups_val.as_array() else {
            continue;
        };
        for group in groups {
            let group_matcher = group.get("matcher").and_then(Value::as_str);
            let Some(hs) = group.get("hooks").and_then(Value::as_array) else {
                continue;
            };
            for h in hs {
                let typ = h.get("type").and_then(Value::as_str).unwrap_or("command");
                if typ != "command" {
                    unsupported = unsupported.saturating_add(1);
                    warnings.push(format!("{ev_name}: non-command hook type '{typ}' skipped"));
                    continue;
                }
                let key = format!("{ev_name}#{counter}");
                counter = counter.saturating_add(1);
                if entries.len() >= MAX_CMD_HOOKS_PER_PLUGIN {
                    warnings.push(format!(
                        "{ev_name}: command hook budget 64 exceeded ({key} skipped)"
                    ));
                    continue;
                }
                let Some(ev_ok) = ev else {
                    warnings.push(format!("{key}: unsupported event '{ev_name}' skipped"));
                    continue;
                };
                let mut runnable = true;
                let matcher = match group_matcher {
                    Some(m) => {
                        match build_entry_matcher(m) {
                            Ok(re) => Some(re),
                            Err(e) => {
                                runnable = false;
                                warnings.push(format!("{key} ({ev_name}): {e} (entry kept for key alignment, never runs)"));
                                None
                            }
                        }
                    }
                    None => None,
                };
                let raw_cmd = h.get("command").and_then(Value::as_str).unwrap_or("");
                let command = expand_plugin_vars(raw_cmd, &root_s, &data_s);
                if command.trim().is_empty() {
                    runnable = false;
                    warnings.push(format!("{key}: empty command (never runs)"));
                }
                let args = h.get("args").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| expand_plugin_vars(s, &root_s, &data_s))
                        .collect::<Vec<_>>()
                });
                let timeout_secs = h
                    .get("timeout")
                    .and_then(Value::as_u64)
                    .unwrap_or(5)
                    .clamp(1, 15);
                let on_failure = match h.get("onFailure").and_then(Value::as_str) {
                    Some("block") => HookFailurePolicy::Block,
                    _ => HookFailurePolicy::Continue,
                };
                entries.push(CommandHookEntry {
                    key,
                    event: ev_ok,
                    matcher,
                    command,
                    args,
                    timeout_secs,
                    on_failure,
                    runnable,
                });
            }
        }
    }
    (entries, unsupported, warnings)
}

fn merge_hooks_value(target: &mut serde_json::Map<String, Value>, src: &Value) {
    let map = src.get("hooks").unwrap_or(src);
    if let Some(obj) = map.as_object() {
        for (k, v) in obj {
            target.insert(k.clone(), v.clone());
        }
    }
}

pub fn load_plugin_command_hooks(
    plugin_root: &Path,
    data_dir: &Path,
    manifest_hooks: Option<&Value>,
) -> (Vec<CommandHookEntry>, usize, Vec<String>) {
    let mut raw_merged = serde_json::Map::new();
    let file = plugin_root.join("hooks").join("hooks.json");
    if file.is_file() {
        if let Ok(text) = std::fs::read_to_string(&file) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                merge_hooks_value(&mut raw_merged, &v);
            }
        }
    }
    if let Some(h) = manifest_hooks {
        if let Some(rel) = h.as_str() {
            if let Ok(p) = super::super::resolve_plugin_rel(plugin_root, rel, false) {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        merge_hooks_value(&mut raw_merged, &v);
                    }
                }
            }
        } else {
            merge_hooks_value(&mut raw_merged, h);
        }
    }
    parse_command_hooks_value(&Value::Object(raw_merged), plugin_root, data_dir)
}

pub(crate) fn filtered_hook_env(
    base_env: &BTreeMap<String, String>,
    plugin_root: &Path,
    data_dir: &Path,
    cwd: &Path,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in base_env {
        if matches!(k.as_str(), "PATH" | "HOME" | "LANG" | "TMPDIR") {
            out.insert(k.clone(), v.clone());
        }
    }
    out.insert(
        "CLAUDE_PLUGIN_ROOT".to_string(),
        plugin_root.to_string_lossy().into_owned(),
    );
    out.insert(
        "CLAUDE_PLUGIN_DATA".to_string(),
        data_dir.to_string_lossy().into_owned(),
    );
    out.insert(
        "CLAUDE_PROJECT_DIR".to_string(),
        cwd.to_string_lossy().into_owned(),
    );
    out
}

pub fn matcher_matches_entry(entry: &CommandHookEntry, subject: &str) -> bool {
    entry.runnable && entry.matcher.as_ref().is_none_or(|re| re.is_match(subject))
}

fn parse_hook_decision(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
    policy: HookFailurePolicy,
) -> CommandHookResult {
    let mut out = CommandHookResult {
        exit_code,
        ..Default::default()
    };
    if exit_code == Some(2) {
        let msg: String = stderr.trim().chars().take(MAX_EXIT2_REASON_CHARS).collect();
        out.deny_reason = Some(if msg.is_empty() {
            "command hook exited with code 2".to_string()
        } else {
            msg
        });
        return out;
    }
    if exit_code != Some(0) {
        let detail = format!("command hook exited with non-zero status {exit_code:?}");
        out.error = Some(detail.clone());
        if policy == HookFailurePolicy::Block {
            out.deny_reason = Some(detail);
        }
        return out;
    }
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return out;
    }
    let parsed: Value = match serde_json::from_str::<Value>(trimmed) {
        Ok(v) if v.is_object() => v,
        _ => {
            let detail = "command hook stdout was not a JSON object".to_string();
            out.error = Some(detail.clone());
            if policy == HookFailurePolicy::Block {
                out.deny_reason = Some(detail);
            }
            return out;
        }
    };
    let specific = parsed.get("hookSpecificOutput").and_then(Value::as_object);
    let perm_deny = specific
        .and_then(|m| m.get("permissionDecision"))
        .and_then(Value::as_str)
        == Some("deny");
    let top_block = parsed.get("decision").and_then(Value::as_str) == Some("block");
    if perm_deny || top_block {
        let reason = specific
            .and_then(|m| m.get("permissionDecisionReason"))
            .and_then(Value::as_str)
            .or_else(|| parsed.get("reason").and_then(Value::as_str))
            .unwrap_or("denied by command hook");
        out.deny_reason = Some(reason.to_string());
    }
    if let Some(ctx_text) = specific
        .and_then(|m| m.get("additionalContext"))
        .and_then(Value::as_str)
        .or_else(|| parsed.get("additionalContext").and_then(Value::as_str))
    {
        if !ctx_text.is_empty() {
            out.context_notes.push(ctx_text.to_string());
        }
    }
    if let Some(sm) = parsed
        .get("systemMessage")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        out.system_message = Some(sm.to_string());
    }
    if parsed.get("continue").and_then(Value::as_bool) == Some(false) {
        out.continue_false = true;
    }
    out
}

pub async fn run_command_hook(
    entry: &CommandHookEntry,
    plugin_root: &Path,
    data_dir: &Path,
    cwd: &Path,
    stdin_json: &str,
    base_env: &BTreeMap<String, String>,
) -> CommandHookResult {
    let mut cmd = if let Some(args) = &entry.args {
        let mut c = tokio::process::Command::new(&entry.command);
        c.args(args);
        c
    } else {
        let mut c = tokio::process::Command::new("/bin/sh");
        c.arg("-c").arg(&entry.command);
        c
    };
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.current_dir(cwd)
        .env_clear()
        .envs(filtered_hook_env(base_env, plugin_root, data_dir, cwd))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let detail = format!("command hook spawn failed: {e}");
            return CommandHookResult {
                deny_reason: if entry.on_failure == HookFailurePolicy::Block {
                    Some(detail.clone())
                } else {
                    None
                },
                error: Some(detail),
                ..Default::default()
            };
        }
    };
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (Some(stdout), Some(stderr)) = (stdout, stderr) else {
        let _ = child.start_kill();
        return CommandHookResult {
            error: Some("command hook stdio pipes missing".to_string()),
            ..Default::default()
        };
    };

    let bytes = stdin_json.as_bytes();
    let mut len = MAX_STDIN_BYTES.min(bytes.len());
    while len > 0 && !stdin_json.is_char_boundary(len) {
        len -= 1;
    }
    let slice = &bytes[..len];

    let fut = async {
        if let Some(mut sin) = stdin {
            let _ = sin.write_all(slice).await;
            drop(sin);
        }
        let out_r = stdout;
        let err_r = stderr;
        let read_out = async {
            let mut v = Vec::new();
            let mut limited = out_r.take(MAX_STDOUT_BYTES_U64.saturating_add(1));
            limited.read_to_end(&mut v).await?;
            v.truncate(MAX_STDOUT_BYTES);
            Ok::<Vec<u8>, io::Error>(v)
        };
        let read_err = async {
            let mut v = Vec::new();
            let mut limited = err_r.take(MAX_STDERR_BYTES_U64.saturating_add(1));
            limited.read_to_end(&mut v).await?;
            v.truncate(MAX_STDERR_BYTES);
            Ok::<Vec<u8>, io::Error>(v)
        };
        let (so, se) = tokio::try_join!(read_out, read_err)?;
        let status = child.wait().await?;
        Ok::<_, io::Error>((so, se, status))
    };

    let secs = entry.timeout_secs.clamp(1, 15);
    match tokio::time::timeout(Duration::from_secs(secs), fut).await {
        Ok(Ok((so, se, status))) => {
            let stdout_s = String::from_utf8_lossy(&so);
            let stderr_s = String::from_utf8_lossy(&se);
            parse_hook_decision(status.code(), &stdout_s, &stderr_s, entry.on_failure)
        }
        Ok(Err(e)) => {
            let detail = format!("command hook io error: {e}");
            CommandHookResult {
                deny_reason: if entry.on_failure == HookFailurePolicy::Block {
                    Some(detail.clone())
                } else {
                    None
                },
                error: Some(detail),
                ..Default::default()
            }
        }
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                if let Ok(pgid) = i32::try_from(pid) {
                    // SAFETY: pgid is a positive process-group id assigned via process_group(0)
                    // to this spawned child; negative pid targets only that process group.
                    let _ = unsafe { libc::kill(-pgid, libc::SIGKILL) };
                }
            }
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            let detail = format!("command hook timed out after {secs}s and was killed");
            CommandHookResult {
                deny_reason: if entry.on_failure == HookFailurePolicy::Block {
                    Some(detail.clone())
                } else {
                    None
                },
                timed_out: true,
                error: Some(detail),
                ..Default::default()
            }
        }
    }
}

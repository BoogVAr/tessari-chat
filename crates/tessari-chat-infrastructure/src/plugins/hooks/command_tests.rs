//! Command hook parser and bounded runner tests (no sleep, no global env mutation).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::json;

use super::*;

static SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("pg6-cmd-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap_or_else(|e| panic!("mkdir: {e}"));
        Self(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, text: &str) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap_or_else(|e| panic!("mkdir: {e}"));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

fn entry_with(
    command: &str,
    args: Option<Vec<&str>>,
    timeout_secs: u64,
    policy: HookFailurePolicy,
) -> CommandHookEntry {
    CommandHookEntry {
        key: "PreToolUse#0".to_string(),
        event: HookEvent::PreToolUse,
        matcher: None,
        command: command.to_string(),
        args: args.map(|a| a.into_iter().map(str::to_string).collect()),
        timeout_secs,
        on_failure: policy,
        runnable: true,
    }
}

#[test]
fn pg6_command_parser_keys_align_with_overview_and_budgets() {
    let td = TempDir::new("parse");
    write(
        &td.path().join(".claude-plugin/plugin.json"),
        &json!({"name":"pk","hooks":"./extra-hooks.json"}).to_string(),
    );
    write(
        &td.path().join("hooks/hooks.json"),
        &json!({"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[
            {"type":"command","command":"echo one","timeout":0},
            {"type":"prompt","prompt":"skip me"},
            {"type":"command","command":"echo two","timeout":99,"args":["a"]}
        ]}],"PostToolUse":[{"hooks":[{"type":"command","command":"echo post","timeout":5}]}]}})
        .to_string(),
    );
    write(
        &td.path().join("extra-hooks.json"),
        &json!({"hooks":{"PreToolUse":[
            {"matcher":"Bash","hooks":[{"type":"command","command":"echo merged"}]},
            {"matcher":"([bad","hooks":[{"type":"command","command":"echo bad"}]},
            {"matcher":"Bash","hooks":[{"type":"prompt","prompt":"skip me"}]}
        ]}})
        .to_string(),
    );

    let parsed =
        crate::plugins::parse_plugin_dir(td.path()).unwrap_or_else(|e| panic!("parse plugin: {e}"));
    let (entries, unsupported, warns) = parse_command_hooks_value(
        &parsed.command_hooks_raw,
        &PathBuf::from(&parsed.plugin_dir),
        &td.path().join("data"),
    );
    let got_keys: std::collections::BTreeSet<String> =
        entries.iter().map(|e| e.key.clone()).collect();
    let want_keys: std::collections::BTreeSet<String> = parsed
        .command_hooks
        .iter()
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(
        got_keys, want_keys,
        "command hook keys must equal plugin_overview keys"
    );
    assert_eq!(entries.len(), parsed.command_hooks.len());
    assert!(unsupported >= 1, "non-command hooks counted unsupported");
    assert!(
        warns.iter().any(|w| w.contains("PreToolUse")),
        "bad regex entry from extra file is warning"
    );

    for e in &entries {
        assert!((1..=15).contains(&e.timeout_secs), "timeout clamp 1..=15");
    }
    let two = entries
        .iter()
        .find(|e| e.key == "PostToolUse#0")
        .unwrap_or_else(|| panic!("PostToolUse#0 present"));
    assert_eq!(two.timeout_secs, 5);
    assert!(two.runnable);
    assert!(
        entries.iter().any(|e| !e.runnable),
        "bad-regex entry is kept with runnable=false"
    );
    let raw_clamp = json!({"PreToolUse":[{"hooks":[
        {"type":"command","command":"a","timeout":0},
        {"type":"command","command":"b","timeout":99},
        {"type":"command","command":"c","args":["x"]}
    ]}]});
    let (ce, _, _) = parse_command_hooks_value(&raw_clamp, td.path(), td.path());
    assert_eq!(
        ce.iter().map(|e| e.timeout_secs).collect::<Vec<_>>(),
        vec![1, 15, 5]
    );
    assert_eq!(ce[2].args.as_deref(), Some(["x".to_string()].as_slice()));

    let (loaded, _, _) = load_plugin_command_hooks(td.path(), &td.path().join("data"), None);
    assert_eq!(
        loaded.len(),
        3,
        "hooks/hooks.json direct load finds 3 command entries (1 prompt skipped)"
    );
}

#[tokio::test]
async fn pg6_command_runner_exec_argv_no_shell_and_json_decisions() {
    let td = TempDir::new("exec");
    let script = td.path().join("ok.sh");
    write(
        &script,
        "#!/bin/sh\ninput=$(cat)\nprintf '%s' '{\"hookSpecificOutput\":{\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"denied by script\",\"additionalContext\":\"ctx note\"},\"systemMessage\":\"sys msg\",\"continue\":false}'\n",
    );
    let e = entry_with(
        "/bin/sh",
        Some(vec![script.to_string_lossy().as_ref()]),
        5,
        HookFailurePolicy::Continue,
    );
    let res = tokio::time::timeout(
        Duration::from_secs(8),
        run_command_hook(&e, td.path(), td.path(), td.path(), "{}", &BTreeMap::new()),
    )
    .await
    .unwrap_or_else(|_| panic!("timed out"));
    assert_eq!(res.exit_code, Some(0));
    assert_eq!(res.deny_reason.as_deref(), Some("denied by script"));
    assert!(res.context_notes.iter().any(|c| c == "ctx note"), "{res:?}");
    assert_eq!(res.system_message.as_deref(), Some("sys msg"));
    assert!(res.continue_false);

    let arg_script = td.path().join("args.sh");
    write(&arg_script, "#!/bin/sh\nprintf '{\"hookSpecificOutput\":{\"additionalContext\":\"%s|%s\"}}' \"$1\" \"$2\"\n");
    let e2 = entry_with(
        "/bin/sh",
        Some(vec![
            arg_script.to_string_lossy().as_ref(),
            "fixed",
            "$(echo evil)",
        ]),
        5,
        HookFailurePolicy::Continue,
    );
    let res2 = tokio::time::timeout(
        Duration::from_secs(8),
        run_command_hook(&e2, td.path(), td.path(), td.path(), "{}", &BTreeMap::new()),
    )
    .await
    .unwrap_or_else(|_| panic!("timed out"));
    assert!(
        res2.context_notes.iter().any(|c| c == "fixed|$(echo evil)"),
        "exec argv must not shell-expand args: {res2:?}"
    );
}

#[tokio::test]
async fn pg6_command_runner_exit2_and_non_json_failure_policies() {
    let td = TempDir::new("exit");
    let s2 = td.path().join("e2.sh");
    write(
        &s2,
        "#!/bin/sh\nprintf '%s' 'block reason from stderr' >&2\nexit 2\n",
    );
    let e = entry_with(
        "/bin/sh",
        Some(vec![s2.to_string_lossy().as_ref()]),
        5,
        HookFailurePolicy::Continue,
    );
    let r = run_command_hook(&e, td.path(), td.path(), td.path(), "{}", &BTreeMap::new()).await;
    assert!(
        r.deny_reason
            .as_deref()
            .is_some_and(|d| d.contains("block reason from stderr")),
        "exit 2 blocks: {r:?}"
    );
    assert_eq!(r.exit_code, Some(2));

    let s_long = td.path().join("long2.sh");
    write(&s_long, "#!/bin/sh\nyes x | head -c 10000 >&2\nexit 2\n");
    let el = entry_with(
        "/bin/sh",
        Some(vec![s_long.to_string_lossy().as_ref()]),
        5,
        HookFailurePolicy::Continue,
    );
    let rl = run_command_hook(&el, td.path(), td.path(), td.path(), "{}", &BTreeMap::new()).await;
    assert!(
        rl.deny_reason
            .as_ref()
            .map(|s| s.chars().count())
            .unwrap_or(0)
            <= 2_000,
        "exit 2 reason capped at 2000 chars"
    );

    let snj = td.path().join("nj.sh");
    write(&snj, "#!/bin/sh\necho 'plain text output not json'\n");
    let rc = run_command_hook(
        &entry_with(
            "/bin/sh",
            Some(vec![snj.to_string_lossy().as_ref()]),
            5,
            HookFailurePolicy::Continue,
        ),
        td.path(),
        td.path(),
        td.path(),
        "{}",
        &BTreeMap::new(),
    )
    .await;
    assert!(
        rc.deny_reason.is_none() && rc.error.is_some(),
        "non-JSON continue policy: {rc:?}"
    );
    let rb = run_command_hook(
        &entry_with(
            "/bin/sh",
            Some(vec![snj.to_string_lossy().as_ref()]),
            5,
            HookFailurePolicy::Block,
        ),
        td.path(),
        td.path(),
        td.path(),
        "{}",
        &BTreeMap::new(),
    )
    .await;
    assert!(rb.deny_reason.is_some(), "non-JSON block policy: {rb:?}");

    let s7 = td.path().join("e7.sh");
    write(&s7, "#!/bin/sh\necho oops\nexit 7\n");
    let r7c = run_command_hook(
        &entry_with(
            "/bin/sh",
            Some(vec![s7.to_string_lossy().as_ref()]),
            5,
            HookFailurePolicy::Continue,
        ),
        td.path(),
        td.path(),
        td.path(),
        "{}",
        &BTreeMap::new(),
    )
    .await;
    assert!(r7c.deny_reason.is_none() && r7c.error.is_some());
    let r7b = run_command_hook(
        &entry_with(
            "/bin/sh",
            Some(vec![s7.to_string_lossy().as_ref()]),
            5,
            HookFailurePolicy::Block,
        ),
        td.path(),
        td.path(),
        td.path(),
        "{}",
        &BTreeMap::new(),
    )
    .await;
    assert!(r7b.deny_reason.is_some());
}

#[tokio::test]
async fn pg6_command_runner_timeout_kills_tail_without_sleep() {
    let td = TempDir::new("timeout");
    let e = entry_with(
        "tail",
        Some(vec!["-f", "/dev/null"]),
        1,
        HookFailurePolicy::Continue,
    );
    let start = std::time::Instant::now();
    let res = tokio::time::timeout(
        Duration::from_secs(6),
        run_command_hook(&e, td.path(), td.path(), td.path(), "{}", &BTreeMap::new()),
    )
    .await
    .unwrap_or_else(|_| panic!("timeout runner hung beyond 6s outer bound"));
    assert!(res.timed_out, "timed out flag expected: {res:?}");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "must kill promptly on 1s budget"
    );
    assert!(
        res.deny_reason.is_none(),
        "continue policy on timeout fails open"
    );

    let eb = entry_with(
        "tail",
        Some(vec!["-f", "/dev/null"]),
        1,
        HookFailurePolicy::Block,
    );
    let rb = tokio::time::timeout(
        Duration::from_secs(6),
        run_command_hook(&eb, td.path(), td.path(), td.path(), "{}", &BTreeMap::new()),
    )
    .await
    .unwrap_or_else(|_| panic!("timeout block runner hung"));
    assert!(
        rb.timed_out && rb.deny_reason.is_some(),
        "block policy on timeout denies: {rb:?}"
    );
}

#[tokio::test]
async fn pg6_command_runner_env_scrub_and_caps() {
    let td = TempDir::new("env");
    let script = td.path().join("env.sh");
    write(&script, "#!/bin/sh\nprintf '{\"hookSpecificOutput\":{\"additionalContext\":\"secret=[%s] home=[%s]\"}}' \"$SECRET_TOKEN\" \"${HOME:+set}\"\n");
    let mut base = BTreeMap::new();
    base.insert("SECRET_TOKEN".to_string(), "super_secret_value".to_string());
    base.insert("API_KEY".to_string(), "sk_live_secret".to_string());
    base.insert("HOME".to_string(), "/Users/test".to_string());
    if let Ok(p) = std::env::var("PATH") {
        base.insert("PATH".to_string(), p);
    }
    let e = entry_with(
        "/bin/sh",
        Some(vec![script.to_string_lossy().as_ref()]),
        5,
        HookFailurePolicy::Continue,
    );
    let r = run_command_hook(&e, td.path(), td.path(), td.path(), "{}", &base).await;
    let ctx = r.context_notes.join("\n");
    assert!(
        ctx.contains("secret=[]"),
        "secret env must be scrubbed in child: {ctx}"
    );
    assert!(!ctx.contains("super_secret_value") && !ctx.contains("sk_live_secret"));
    assert!(ctx.contains("home=[set]"));

    let s_count = td.path().join("count.sh");
    write(&s_count, "#!/bin/sh\nn=$(wc -c | tr -d ' ')\nprintf '{\"hookSpecificOutput\":{\"additionalContext\":\"bytes=%s\"}}' \"$n\"\n");
    let ec = entry_with(
        "/bin/sh",
        Some(vec![s_count.to_string_lossy().as_ref()]),
        5,
        HookFailurePolicy::Continue,
    );
    let big_stdin = "a".repeat(300_000);
    let rc = run_command_hook(&ec, td.path(), td.path(), td.path(), &big_stdin, &base).await;
    assert!(
        rc.context_notes.iter().any(|c| c == "bytes=262144"),
        "stdin capped at 256 KiB: {rc:?}"
    );

    let s_big = td.path().join("big.sh");
    write(
        &s_big,
        "#!/bin/sh\ndd if=/dev/zero bs=1024 count=1300 2>/dev/null\n",
    );
    let eb = entry_with(
        "/bin/sh",
        Some(vec![s_big.to_string_lossy().as_ref()]),
        5,
        HookFailurePolicy::Continue,
    );
    let start = std::time::Instant::now();
    let _ = tokio::time::timeout(
        Duration::from_secs(6),
        run_command_hook(&eb, td.path(), td.path(), td.path(), "{}", &base),
    )
    .await
    .unwrap_or_else(|_| panic!("large stdout runner hung (pipe deadlock or unbounded read)"));
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[test]
fn pg6_filtered_env_allowlist_strips_secrets_and_injects_plugin_vars() {
    let mut base = BTreeMap::new();
    base.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    base.insert("HOME".to_string(), "/home/x".to_string());
    base.insert(
        "AWS_SECRET_ACCESS_KEY".to_string(),
        "aws-secret".to_string(),
    );
    base.insert("TOKEN".to_string(), "tok".to_string());
    base.insert("RANDOM_OTHER".to_string(), "x".to_string());
    let filtered = super::command_hooks::filtered_hook_env(
        &base,
        Path::new("/plugin"),
        Path::new("/data"),
        Path::new("/cwd"),
    );
    assert_eq!(
        filtered.get("PATH").map(String::as_str),
        Some("/usr/bin:/bin")
    );
    assert!(
        !filtered.contains_key("AWS_SECRET_ACCESS_KEY")
            && !filtered.contains_key("TOKEN")
            && !filtered.contains_key("RANDOM_OTHER")
    );
    assert_eq!(
        filtered.get("CLAUDE_PLUGIN_ROOT").map(String::as_str),
        Some("/plugin")
    );
    assert_eq!(
        filtered.get("CLAUDE_PLUGIN_DATA").map(String::as_str),
        Some("/data")
    );
}

#[test]
fn pg6_matcher_matches_entry_tool_names() {
    let mut e = entry_with("echo", None, 5, HookFailurePolicy::Continue);
    e.matcher = regex::RegexBuilder::new("^(?:Bash|Edit)$")
        .case_insensitive(true)
        .build()
        .ok();
    assert!(super::command_hooks::matcher_matches_entry(&e, "Bash"));
    assert!(super::command_hooks::matcher_matches_entry(&e, "bash"));
    assert!(!super::command_hooks::matcher_matches_entry(
        &e,
        "BashExtra"
    ));
}

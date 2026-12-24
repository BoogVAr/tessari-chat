//! Slice B1 tests: dsh-bash-local timeouts/truncation/refusals + dsh-jobs-local jobs.

use std::path::{Path, PathBuf};

struct JobGuard {
    wd: String,
    ids: Vec<String>,
}

impl JobGuard {
    fn track(&mut self, text: &str) -> Option<String> {
        let id = extract_job_id(text);
        if let Some(id) = &id {
            self.ids.push(id.clone());
        }
        id
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        for id in &self.ids {
            let _ = super::execute_tool(
                "job_kill",
                &format!("{{\"job_id\":\"{id}\",\"reason\":\"test cleanup\"}}"),
                Some(&self.wd),
            );
            let _ = super::execute_tool(
                "job_output",
                &format!("{{\"job_id\":\"{id}\",\"wait\":true,\"timeout_ms\":5000}}"),
                Some(&self.wd),
            );
        }
    }
}

fn extract_job_id(text: &str) -> Option<String> {
    let pos = text.find("bash-")?;
    let tail = &text[pos..];
    let hex: String = tail[5..].chars().take(16).collect();
    if hex.len() == 16 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("bash-{hex}"))
    } else {
        None
    }
}

fn tmp_root(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("b1-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("mkdir root");
    d
}

fn run_tool(name: &str, args: &str, wd: &Path) -> Result<String, String> {
    super::execute_tool(name, args, Some(wd.to_str().expect("utf8 wd")))
}

#[test]
fn b1_bash_schema_and_domain_refusals_exact() {
    let root = tmp_root("refuse");
    let wd = root.to_str().expect("utf8");

    assert_eq!(
        super::execute_tool("bash", r#"{"command":"ls"}"#, Some(wd)).unwrap_err(),
        "invalid arguments: missing required property \"description\""
    );
    assert_eq!(
        super::execute_tool("bash", r#"{"description":123,"command":"ls"}"#, Some(wd)).unwrap_err(),
        "invalid arguments: \"description\" must be a string"
    );
    assert_eq!(
        super::execute_tool("bash", r#"{"description":"x","command":true}"#, Some(wd)).unwrap_err(),
        "invalid arguments: \"command\" must be a string"
    );
    assert_eq!(
        super::execute_tool(
            "bash",
            r#"{"description":"x","command":"ls","timeoutMs":null}"#,
            Some(wd)
        )
        .unwrap_err(),
        "invalid arguments: \"timeoutMs\" must be a number"
    );
    assert_eq!(
        super::execute_tool("bash", r#"{"description":"x","command":"   "}"#, Some(wd))
            .unwrap_err(),
        "invalid command: expected a non-empty string"
    );
    assert_eq!(
        super::execute_tool("bash", r#"{"description":"   ","command":"ls"}"#, Some(wd))
            .unwrap_err(),
        "invalid description: expected a non-empty string"
    );
    assert_eq!(
        super::execute_tool(
            "bash",
            r#"{"description":"x","command":"ls","timeoutMs":0}"#,
            Some(wd)
        )
        .unwrap_err(),
        "invalid timeoutMs: expected a positive number, got 0"
    );
    assert_eq!(
        super::execute_tool(
            "bash",
            r#"{"description":"x","command":"ls","timeoutMs":-5}"#,
            Some(wd)
        )
        .unwrap_err(),
        "invalid timeoutMs: expected a positive number, got -5"
    );
    assert_eq!(
        run_tool("job_output", r#"{"job_id":""}"#, &root).unwrap_err(),
        "invalid job_id: expected a non-empty string, got \"\""
    );
    assert_eq!(
        run_tool("job_output", r#"{"job_id":"bash-0123456789abcdef"}"#, &root).unwrap_err(),
        "unknown job bash-0123456789abcdef"
    );
    assert_eq!(
        run_tool("job_kill", r#"{"job_id":"bash-0123456789abcdef"}"#, &root).unwrap_err(),
        "unknown job bash-0123456789abcdef"
    );
    assert_eq!(
        run_tool("job_list", "{}", &root).expect("job_list ok"),
        "(no background jobs)"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn b1_bash_truncation_keeps_64k_tail_and_writes_full_spill_files() {
    let root = tmp_root("trunc");
    let cmd_real = r#"python3 -c "import sys; sys.stdout.write('a'*100000 + 'ENDMARK'); sys.stderr.write('b'*70000 + 'ERRMARK')" "#;
    let out = run_tool(
        "bash",
        &serde_json::json!({"description":"Produce large stdout and stderr","command":cmd_real})
            .to_string(),
        &root,
    )
    .expect("bash completes");

    assert!(
        out.contains("ENDMARK"),
        "stdout tail retained: {}",
        &out[out.len().saturating_sub(600)..]
    );
    assert!(out.contains("ERRMARK"), "stderr tail retained");
    assert!(
        out.contains("[output truncated; full output: "),
        "truncation notice present: {}",
        &out[..out.len().min(200)]
    );
    assert!(out.contains("[stderr]"), "stderr section marker present");
    let paths: Vec<&str> = out
        .split("[output truncated; full output: ")
        .skip(1)
        .filter_map(|rest| rest.split('\n').next())
        .map(|s| s.trim_end_matches(']'))
        .collect();
    assert_eq!(
        paths.len(),
        2,
        "one spill path per truncated stream: {paths:?}"
    );
    for p in paths {
        let path = Path::new(p);
        assert!(path.is_file(), "spill file exists at {p}");
        let bytes = std::fs::read(path).expect("read spill");
        assert!(
            bytes.len() >= 70_000,
            "spill holds full stream ({})",
            bytes.len()
        );
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn b1_foreground_promote_background_start_and_consuming_cursor() {
    let root = tmp_root("jobs");
    let mut guard = JobGuard {
        wd: root.to_string_lossy().into_owned(),
        ids: Vec::new(),
    };

    // 1. Promote on timeout.
    let promoted = run_tool(
        "bash",
        r#"{"description":"Block until signal","command":"python3 -c 'import signal; signal.pause()'","timeoutMs":250}"#,
        &root,
    )
    .expect("promoted result");
    assert!(
        promoted.contains("[still running after 250ms; moved to background job bash-"),
        "{promoted}"
    );
    assert!(promoted.contains("The command keeps running in the background. You will be notified when it finishes; read newer output with job_output, stop it with job_kill."), "{promoted}");
    let jid = guard.track(&promoted).expect("job id in promoted output");

    let list_running = run_tool("job_list", "{}", &root).expect("job_list");
    assert!(
        list_running.contains(&format!("{jid} [bash] running")),
        "{list_running}"
    );

    let kill_res = run_tool(
        "job_kill",
        &serde_json::json!({"job_id": jid, "reason": "b1 stop"}).to_string(),
        &root,
    )
    .expect("job_kill");
    assert_eq!(kill_res, format!("requested cancellation of job {jid}"));

    let waited = run_tool(
        "job_output",
        &serde_json::json!({"job_id": jid, "wait": true, "timeout_ms": 10000}).to_string(),
        &root,
    )
    .expect("job_output wait");
    assert!(
        waited.contains("[status: killed"),
        "killed status after job_kill: {waited}"
    );
    assert!(
        waited.contains("b1 stop"),
        "kill reason in detail: {waited}"
    );

    // 2. run_in_background and consuming cursor + nonzero exit = completed.
    let bg = run_tool(
        "bash",
        r#"{"description":"Background echo and exit","command":"printf 'hello-bg'","run_in_background":true}"#,
        &root,
    )
    .expect("background start");
    assert!(bg.starts_with("started background job bash-"), "{bg}");
    let bg_id = guard.track(&bg).expect("bg job id");

    let r1 = run_tool(
        "job_output",
        &serde_json::json!({"job_id": bg_id, "wait": true, "timeout_ms": 10000}).to_string(),
        &root,
    )
    .expect("read bg");
    assert_eq!(
        r1, "hello-bg\n[status: completed, exit code: 0]",
        "cursor first read: {r1:?}"
    );

    let r2 = run_tool(
        "job_output",
        &serde_json::json!({"job_id": bg_id}).to_string(),
        &root,
    )
    .expect("read bg 2");
    assert_eq!(
        r2, "(no new output)\n[status: completed, exit code: 0]",
        "cursor consumed: {r2:?}"
    );

    let killed_already = run_tool(
        "job_kill",
        &serde_json::json!({"job_id": bg_id}).to_string(),
        &root,
    )
    .expect("kill finished");
    assert_eq!(
        killed_already,
        format!("job {bg_id} had already finished [status: completed, exit code: 0]")
    );

    // 3. Nonzero background exit is status completed with exit code detail.
    let bg_fail = run_tool(
        "bash",
        r#"{"description":"Fail with code seven","command":"exit 7","run_in_background":true}"#,
        &root,
    )
    .expect("bg fail start");
    let fail_id = guard.track(&bg_fail).expect("fail id");
    let rf = run_tool(
        "job_output",
        &serde_json::json!({"job_id": fail_id, "wait": true, "timeout_ms": 10000}).to_string(),
        &root,
    )
    .expect("read fail");
    assert_eq!(
        rf,
        "(no new output)
[status: completed, exit code: 7]",
        "nonzero exit reported as completed: {rf}"
    );

    // 4. wait timeout validation and cross-owner isolation.
    assert_eq!(
        run_tool(
            "job_output",
            &serde_json::json!({"job_id": fail_id, "wait": true, "timeout_ms": 0}).to_string(),
            &root
        )
        .unwrap_err(),
        "invalid wait timeout: expected a positive number of milliseconds, got 0"
    );
    let other_root = tmp_root("other-owner");
    let cross = run_tool(
        "job_output",
        &serde_json::json!({"job_id": fail_id}).to_string(),
        &other_root,
    )
    .unwrap_err();
    assert_eq!(
        cross,
        format!("job {fail_id} belongs to another session"),
        "{cross}"
    );
    let list_other = run_tool("job_list", "{}", &other_root).expect("job_list ok");
    assert!(
        !list_other.contains(&fail_id),
        "foreign job not listed: {list_other}"
    );
    assert_eq!(
        run_tool("job_list", "{}", &other_root).expect("job_list ok"),
        "(no background jobs)"
    );
    let _ = std::fs::remove_dir_all(&other_root);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn b1_admission_limit_refusal_and_foreground_direct_fallback() {
    let root = tmp_root("limit");
    let mut guard = JobGuard {
        wd: root.to_string_lossy().into_owned(),
        ids: Vec::new(),
    };

    let mut ids = Vec::new();
    for i in 0..10 {
        let out = run_tool(
            "bash",
            &serde_json::json!({"description": format!("Hold slot {i}"), "command": "python3 -c 'import signal; signal.pause()'", "run_in_background": true}).to_string(),
            &root,
        )
        .expect("10 background jobs accepted");
        let id = extract_job_id(&out).expect("job id in bg start");
        guard.ids.push(id.clone());
        ids.push(id);
    }

    let extra_bg = run_tool(
        "bash",
        r#"{"description":"Eleventh background job","command":"echo should-refuse","run_in_background":true}"#,
        &root,
    )
    .unwrap_err();
    assert_eq!(
        extra_bg,
        "background job limit reached for this owner (limit: 10); use job_kill to stop an unneeded job, wait for it to finish, then retry"
    );

    // Foreground when limit full falls back to run_direct (deadline kill, NOT promote).
    let direct_timed = run_tool(
        "bash",
        r#"{"description":"Direct fallback timeout","command":"python3 -c 'import signal; signal.pause()'","timeoutMs":200}"#,
        &root,
    )
    .expect("run_direct returns rendered result");
    assert!(
        direct_timed.contains("[timed out after 200ms]"),
        "run_direct timed out marker: {direct_timed}"
    );
    assert!(
        !direct_timed.contains("moved to background job"),
        "run_direct does not promote: {direct_timed}"
    );
    assert!(
        direct_timed.contains("[killed by signal:"),
        "run_direct reports signal termination: {direct_timed}"
    );

    let direct_ok = run_tool(
        "bash",
        r#"{"description":"Direct fallback echo","command":"printf 'direct-ok'"}"#,
        &root,
    )
    .expect("run_direct echo");
    assert_eq!(direct_ok, "direct-ok");

    // Cross-owner kill is also isolated.
    let other = tmp_root("limit-other");
    let cross_kill = run_tool(
        "job_kill",
        &serde_json::json!({"job_id": ids[0], "reason": "foreign"}).to_string(),
        &other,
    )
    .unwrap_err();
    assert_eq!(
        cross_kill,
        format!("job {} belongs to another session", ids[0])
    );

    for id in &ids {
        run_tool(
            "job_kill",
            &serde_json::json!({"job_id": id, "reason": "limit cleanup"}).to_string(),
            &root,
        )
        .expect("cleanup kill");
        let waited = run_tool(
            "job_output",
            &serde_json::json!({"job_id": id, "wait": true, "timeout_ms": 8000}).to_string(),
            &root,
        )
        .expect("cleanup wait");
        assert!(
            waited.contains("[status: killed"),
            "killed after cleanup: {waited}"
        );
    }
    drop(guard);
    let _ = std::fs::remove_dir_all(&other);
    let _ = std::fs::remove_dir_all(&root);
}

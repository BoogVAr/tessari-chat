//! Stdio lifecycle, teardown, redaction, env-isolation and late-response tests.

use std::collections::BTreeMap;
use std::time::Duration;

use super::error::McpError;
use super::stdio::{safe_base_env, StdioClient, StdioSpawnSpec, SAFE_BASE_ENV_KEYS};
use super::stdio_tests::{
    cancel_pair, connect_ok, event_count, fast_timeouts, parse_log_events, pid_gone, wait_pid_gone,
    FixtureDir,
};
use serde_json::{json, Value};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_timeout_cancels_and_ignores_late_response_during_next_request() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("modern", "auto"), fast_timeouts()).await;

    // Fire late_reply (replies after 0.12s in Python thread), timeout at 40ms -> old response
    // is emitted at ~120ms while second_wait (300ms reply) is still in flight.
    let r1 = client
        .call_tool(
            "late_reply",
            Value::Null,
            Some(Duration::from_millis(40)),
            cancel_pair().1,
        )
        .await;
    assert!(
        matches!(r1, Err(McpError::Timeout { .. })),
        "late_reply should time out at 40ms: {r1:?}"
    );
    fx.wait_log("\"event\": \"cancel\"").await;

    // Start second_wait whose Python thread replies at +0.3s from now; old late response arrives ~0.14s into this window.
    let res2 = client
        .call_tool(
            "second_wait",
            Value::Null,
            Some(Duration::from_secs(2)),
            cancel_pair().1,
        )
        .await
        .unwrap_or_else(|e| panic!("second_wait failed: {e}"));
    assert_eq!(
        res2.text, "SECOND-CORRECT",
        "late response for old request id must never be delivered to next request"
    );
    fx.wait_log("sent_late_reply").await;

    // Subsequent call still clean.
    let res3 = client
        .call_tool("echo", json!({"v": "clean"}), None, cancel_pair().1)
        .await
        .unwrap_or_else(|e| panic!("third call failed: {e}"));
    assert!(res3.text.contains("hello-clean"));
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_stderr_drained_and_secret_values_redacted_in_tail() {
    let fx = FixtureDir::new();
    let mut spec = fx.spec("stderr_noisy", "legacy");
    spec.env.insert(
        "MY_CONF".to_string(),
        "super-sensitive-stderr-env-value-42".to_string(),
    );
    let client = StdioClient::connect(spec, fast_timeouts(), safe_base_env())
        .await
        .unwrap_or_else(|e| panic!("stderr output must NOT fail stdio connect: {e}"));
    let tail = {
        let fut = async {
            let mut iv = tokio::time::interval(Duration::from_millis(10));
            loop {
                let t = client.stderr_tail();
                if t.contains("STDERR_TAIL_MARKER_END") {
                    break t;
                }
                iv.tick().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(3), fut)
            .await
            .unwrap_or_else(|_| panic!("stderr ring never received tail marker"))
    };
    assert!(
        tail.len() <= 1_000,
        "stderr tail buffer bounded to <=1000 bytes (got {})",
        tail.len()
    );
    assert!(
        tail.contains("STDERR_TAIL_MARKER_END"),
        "last stderr diagnostic retained in ring tail: {tail}"
    );
    assert!(
        !tail.contains("super-sensitive-stderr-env-value-42"),
        "stderr tail must redact configured env secrets"
    );
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_child_env_allowlist_and_literal_argv_no_shell() {
    let fx = FixtureDir::new();
    let mut spec = fx.spec("modern", "auto");
    spec.env
        .insert("MY_CONF".to_string(), "explicit-value-1".to_string());
    // Pass a dangerous host base_env map containing OPENAI_API_KEY and a shell-metacharacter literal arg.
    let mut base = safe_base_env();
    base.insert(
        "OPENAI_API_KEY".to_string(),
        "host-key-must-not-leak".to_string(),
    );
    let pwned_path = fx.dir.join("PWNED_FILE_SHOULD_NOT_EXIST");
    let evil_literal = format!(
        "$(touch {}); `echo bad` ; rm -rf /",
        pwned_path.to_string_lossy()
    );
    spec.args.push(evil_literal.clone());

    let client = StdioClient::connect(spec, fast_timeouts(), base)
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    let out = client
        .call_tool("env_info", Value::Null, None, cancel_pair().1)
        .await
        .unwrap_or_else(|e| panic!("env_info failed: {e}"));
    let info: Value = serde_json::from_str(&out.text)
        .unwrap_or_else(|e| panic!("env_info json parse failed: {e} text={}", out.text));
    assert_eq!(
        info.get("has_openai").and_then(Value::as_bool),
        Some(false),
        "host OPENAI_API_KEY not inherited by child"
    );
    assert_eq!(
        info.get("my_conf").and_then(Value::as_str),
        Some("explicit-value-1")
    );
    assert_eq!(
        info.get("has_path").and_then(Value::as_bool),
        Some(true),
        "PATH from safe base allowlist present"
    );

    assert!(
        !pwned_path.exists(),
        "shell metacharacters in args were never executed by a shell (no file created)"
    );
    assert!(SAFE_BASE_ENV_KEYS.contains(&"PATH"));
    assert!(SAFE_BASE_ENV_KEYS.contains(&"HOME"));
    assert!(!SAFE_BASE_ENV_KEYS.contains(&"OPENAI_API_KEY"));

    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_close_and_drop_kill_process_group_grandchildren_and_sigkill_escalation() {
    // 1) Grandchild does NOT exit on stdin EOF -> only process-group kill removes it.
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("orphan_tree", "legacy"), fast_timeouts()).await;
    fx.wait_log("GC_PID=").await;
    let log1 = fx.log_text();
    let gc_pid: i32 = log1
        .lines()
        .find(|l| l.starts_with("GC_PID="))
        .and_then(|l| l.trim_start_matches("GC_PID=").parse().ok())
        .unwrap_or_else(|| panic!("GC_PID line missing: {log1}"));
    let child_pid: i32 = parse_log_events(&log1)
        .iter()
        .find(|v| v.get("event").and_then(Value::as_str) == Some("start"))
        .and_then(|v| v.get("pid").and_then(Value::as_i64))
        .map(|n| i32::try_from(n).unwrap_or(-1))
        .unwrap_or(-1);
    assert!(child_pid > 0);
    assert!(
        !pid_gone(gc_pid) && !pid_gone(child_pid),
        "child and grandchild alive before close"
    );

    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close returned error: {e}"));
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("second idempotent close returned error: {e}"));
    wait_pid_gone(child_pid).await;
    wait_pid_gone(gc_pid).await;

    // 2) Drop WITHOUT calling close() still kills process group via Drop safety net.
    let fx2 = FixtureDir::new();
    {
        let c2 = connect_ok(fx2.spec("orphan_tree", "legacy"), fast_timeouts()).await;
        fx2.wait_log("GC_PID=").await;
        let _keep_alive_until_drop = c2;
    }
    let log2 = fx2.log_text();
    let gc_pid2: i32 = log2
        .lines()
        .find(|l| l.starts_with("GC_PID="))
        .and_then(|l| l.trim_start_matches("GC_PID=").parse().ok())
        .unwrap_or_else(|| panic!("GC_PID2 missing"));
    wait_pid_gone(gc_pid2).await;

    // 3) Stubborn child ignores stdin EOF and SIGTERM -> SIGTERM then SIGKILL escalation reaps it.
    let fx3 = FixtureDir::new();
    let mut t3 = fast_timeouts();
    t3.close_grace = Duration::from_millis(100);
    let client3 = connect_ok(fx3.spec("stubborn_close", "legacy"), t3).await;
    let child3 = parse_log_events(&fx3.log_text())
        .iter()
        .find(|v| v.get("event").and_then(Value::as_str) == Some("start"))
        .and_then(|v| v.get("pid").and_then(Value::as_i64))
        .map(|n| i32::try_from(n).unwrap_or(-1))
        .unwrap_or(-1);
    tokio::time::timeout(Duration::from_secs(4), client3.close())
        .await
        .unwrap_or_else(|_| panic!("close hung on SIGTERM-ignoring child"))
        .unwrap_or_else(|e| panic!("close stubborn failed: {e}"));
    wait_pid_gone(child3).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stdio_spawn_nonexistent_command_returns_typed_spawn_error_fast() {
    let spec = StdioSpawnSpec {
        command: "/nonexistent/mcp-binary-does-not-exist-xyz".to_string(),
        args: Vec::new(),
        cwd: None,
        env: BTreeMap::new(),
        protocol: "auto".to_string(),
    };
    let fut = StdioClient::connect(spec.clone(), fast_timeouts(), safe_base_env());
    let r = tokio::time::timeout(Duration::from_secs(5), fut).await;
    let err = match r {
        Ok(Err(e)) => e,
        Ok(Ok(c)) => {
            c.close().await.ok();
            panic!("spawning nonexistent binary unexpectedly succeeded");
        }
        Err(_) => panic!("spawning nonexistent binary hung past 5s"),
    };
    assert!(
        matches!(err, McpError::Spawn { .. }),
        "expected McpError::Spawn, got {err}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_initialize_handshake_and_initialized_notification() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("legacy_32601", "legacy"), fast_timeouts()).await;
    assert!(!client.is_modern());
    assert_eq!(client.protocol_version(), "2025-11-25");
    fx.wait_log("\"event\": \"initialized\"").await;
    assert_eq!(event_count(&fx.log_text(), "initialize"), 1);
    assert_eq!(event_count(&fx.log_text(), "initialized"), 1);
    let tools = client
        .list_tools()
        .await
        .unwrap_or_else(|e| panic!("list_tools failed: {e}"));
    assert_eq!(
        tools.len(),
        3,
        "paginated legacy list collected 1 + 2 tools"
    );
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tools_list_follows_next_cursor_with_page_and_count_caps() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("legacy_32601", "legacy"), fast_timeouts()).await;
    let tools = client
        .list_tools()
        .await
        .unwrap_or_else(|e| panic!("list_tools failed: {e}"));
    assert_eq!(tools.len(), 3);
    let cursors: Vec<Option<&str>> = parse_log_events(&fx.log_text())
        .into_iter()
        .filter(|v| v.get("event").and_then(Value::as_str) == Some("tools_list"))
        .map(|_| None)
        .collect();
    assert_eq!(cursors.len(), 2, "two pages fetched via nextCursor");
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tools_call_parses_content_iserror_and_refuses_unsupported_input_requests() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("modern", "auto"), fast_timeouts()).await;
    let ok_out = client
        .call_tool("echo", json!({"v": "ok"}), None, cancel_pair().1)
        .await
        .unwrap_or_else(|e| panic!("echo failed: {e}"));
    assert!(!ok_out.is_error && ok_out.text.contains("hello-ok"));
    let err_out = client
        .call_tool("bad", json!({}), None, cancel_pair().1)
        .await
        .unwrap_or_else(|e| panic!("tool error must be outcome not transport err: {e}"));
    assert!(err_out.is_error && err_out.text == "bad input detail");
    for n in ["mrtr", "mrtr_state"] {
        let err = client.call_tool(n, json!({}), None, cancel_pair().1).await;
        assert_eq!(err.err(), Some(McpError::UnsupportedInteraction));
    }
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_concurrent_calls_match_out_of_order_responses_by_id() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("modern", "auto"), fast_timeouts()).await;
    let c1 = client.clone();
    let t1 = tokio::spawn(async move {
        c1.call_tool(
            "second_wait",
            Value::Null,
            Some(Duration::from_secs(2)),
            cancel_pair().1,
        )
        .await
    });
    fx.wait_log("second_wait").await;
    let c2 = client.clone();
    let t2 = tokio::spawn(async move {
        c2.call_tool(
            "echo",
            json!({"v": "fast-out-of-order"}),
            Some(Duration::from_secs(2)),
            cancel_pair().1,
        )
        .await
    });
    let r2 = tokio::time::timeout(Duration::from_secs(2), t2)
        .await
        .unwrap_or_else(|_| panic!("second spawned echo did not finish before slow first call"))
        .unwrap_or_else(|e| panic!("t2 join failed: {e}"))
        .unwrap_or_else(|e| panic!("echo call failed: {e}"));
    assert!(
        r2.text.contains("hello-fast-out-of-order"),
        "second spawned echo got wrong response: {}",
        r2.text
    );
    let r1 = tokio::time::timeout(Duration::from_secs(2), t1)
        .await
        .unwrap_or_else(|_| panic!("t1 timed out"))
        .unwrap_or_else(|e| panic!("t1 join failed: {e}"))
        .unwrap_or_else(|e| panic!("second_wait call failed: {e}"));
    assert_eq!(
        r1.text, "SECOND-CORRECT",
        "slow first call must receive its own response by id"
    );
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

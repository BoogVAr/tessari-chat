//! Real stdio integration tests against local Python MCP fixture processes (no `npx`, no network).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::watch;

use super::error::McpError;
use super::stdio::{safe_base_env, StdioClient, StdioSpawnSpec, StdioTimeouts};
use super::stdio_fixture_py::FIXTURE_PY;

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(1);

pub(super) struct FixtureDir {
    pub(super) dir: PathBuf,
    pub(super) script: PathBuf,
    pub(super) log: PathBuf,
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl FixtureDir {
    pub(super) fn new() -> Self {
        let n = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mcp-stdio-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("mkdir fixture dir failed: {e}"));
        let script = dir.join("fixture.py");
        std::fs::write(&script, FIXTURE_PY)
            .unwrap_or_else(|e| panic!("write fixture py failed: {e}"));
        let log = dir.join("events.log");
        std::fs::write(&log, b"").unwrap_or_else(|e| panic!("touch log failed: {e}"));
        Self { dir, script, log }
    }

    pub(super) fn spec(&self, mode: &str, protocol: &str) -> StdioSpawnSpec {
        StdioSpawnSpec {
            command: python_bin(),
            args: vec![
                "-u".to_string(),
                self.script.to_string_lossy().into_owned(),
                mode.to_string(),
                self.log.to_string_lossy().into_owned(),
            ],
            cwd: Some(self.dir.to_string_lossy().into_owned()),
            env: BTreeMap::new(),
            protocol: protocol.to_string(),
        }
    }

    pub(super) fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    pub(super) async fn wait_log(&self, needle: &str) {
        let fut = async {
            let mut iv = tokio::time::interval(Duration::from_millis(10));
            loop {
                if self.log_text().contains(needle) {
                    break;
                }
                iv.tick().await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(4), fut)
            .await
            .is_err()
        {
            panic!(
                "timed out waiting for fixture log substring {needle:?}; log={}",
                self.log_text()
            );
        }
    }
}

fn python_bin() -> String {
    let mut candidates = Vec::new();
    if let Some(paths) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&paths) {
            candidates.push(p.join("python3"));
        }
    }
    candidates.push(PathBuf::from("/usr/bin/python3"));
    for c in candidates {
        if c.is_file() {
            return c.to_string_lossy().into_owned();
        }
    }
    panic!("no python3 interpreter found on host for stdio fixture tests");
}

pub(super) fn fast_timeouts() -> StdioTimeouts {
    StdioTimeouts {
        probe: Duration::from_millis(600),
        init: Duration::from_millis(3_000),
        list: Duration::from_millis(2_000),
        call: Duration::from_millis(2_000),
        close_grace: Duration::from_millis(150),
    }
}

pub(super) async fn connect_ok(spec: StdioSpawnSpec, t: StdioTimeouts) -> StdioClient {
    match StdioClient::connect(spec, t, safe_base_env()).await {
        Ok(c) => c,
        Err(e) => {
            panic!("expected stdio connect Ok, got error: {e} (note: stderr tail if any follows)")
        }
    }
}

pub(super) fn parse_log_events(log: &str) -> Vec<Value> {
    log.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect()
}

pub(super) fn event_count(log: &str, name: &str) -> usize {
    parse_log_events(log)
        .iter()
        .filter(|v| v.get("event").and_then(Value::as_str) == Some(name))
        .count()
}

pub(super) fn pid_gone(pid: i32) -> bool {
    let out = std::process::Command::new("/bin/ps")
        .arg("-p")
        .arg(pid.to_string())
        .arg("-o")
        .arg("stat=")
        .output();
    match out {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            s.is_empty()
        }
        Err(_) => true,
    }
}

pub(super) async fn wait_pid_gone(pid: i32) {
    let fut = async {
        let mut iv = tokio::time::interval(Duration::from_millis(20));
        loop {
            if pid_gone(pid) {
                break;
            }
            iv.tick().await;
        }
    };
    assert!(
        tokio::time::timeout(Duration::from_secs(5), fut)
            .await
            .is_ok(),
        "process {pid} still alive after teardown deadline (ps shows it running)"
    );
}

pub(super) fn cancel_pair() -> (watch::Sender<bool>, watch::Receiver<bool>) {
    watch::channel(false)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modern_discover_selects_mutual_version_and_parses_capabilities() {
    let fx = FixtureDir::new();
    let spec = fx.spec("modern", "auto");
    let client = connect_ok(spec, fast_timeouts()).await;
    assert!(client.is_modern(), "modern server negotiated modern era");
    assert_eq!(client.protocol_version(), "2026-07-28");
    assert_eq!(
        event_count(&fx.log_text(), "initialize"),
        0,
        "modern stdio probe result does NOT run legacy initialize"
    );

    let tools = client
        .list_tools()
        .await
        .unwrap_or_else(|e| panic!("list_tools failed: {e}"));
    assert_eq!(tools.len(), 3, "modern tools/list returned 3 tools");
    let out = client
        .call_tool(
            "echo",
            json!({"v": "abc"}),
            Some(Duration::from_secs(2)),
            cancel_pair().1,
        )
        .await
        .unwrap_or_else(|e| panic!("echo call failed: {e}"));
    assert!(!out.is_error);
    assert!(
        out.text.contains("hello-abc"),
        "echo text present: {}",
        out.text
    );
    assert!(
        out.text.contains("image"),
        "non-text block placeholder present"
    );

    // Stdio modern params carry inline _meta and original tool name unchanged on wire.
    let calls: Vec<Value> = parse_log_events(&fx.log_text())
        .into_iter()
        .filter(|v| v.get("event").and_then(Value::as_str) == Some("tools_call"))
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].get("name").and_then(Value::as_str), Some("echo"));
    assert_eq!(
        calls[0].get("meta_present").and_then(Value::as_bool),
        Some(true),
        "modern stdio tools/call carries inline _meta"
    );

    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_initialize_sends_initialized_notification_on_stdio() {
    for mode in ["legacy_32601", "legacy_32602"] {
        let fx = FixtureDir::new();
        let client = connect_ok(fx.spec(mode, "auto"), fast_timeouts()).await;
        assert!(!client.is_modern(), "legacy fallback selected legacy era");
        assert_eq!(client.protocol_version(), "2025-11-25");
        fx.wait_log("\"event\": \"initialized\"").await;
        assert_eq!(event_count(&fx.log_text(), "initialize"), 1);
        assert_eq!(
            event_count(&fx.log_text(), "initialized"),
            1,
            "notifications/initialized sent once after init"
        );
        // Fixture refuses any request before initialized -> list_tools success proves order.
        let tools = client
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("legacy list_tools failed ({mode}): {e}"));
        assert_eq!(
            tools.len(),
            3,
            "two pages of legacy tools collected via cursor"
        );
        client
            .close()
            .await
            .unwrap_or_else(|e| panic!("close failed: {e}"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_probe_timeout_falls_back_to_legacy_initialize() {
    let fx = FixtureDir::new();
    let mut t = fast_timeouts();
    t.probe = Duration::from_millis(120);
    let start = std::time::Instant::now();
    let client = connect_ok(fx.spec("slow_discover", "auto"), t).await;
    assert!(!client.is_modern());
    assert_eq!(client.protocol_version(), "2025-11-25");
    assert_eq!(event_count(&fx.log_text(), "initialize"), 1);
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "probe timeout fallback stayed bounded"
    );
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_probe_unsupported_version_32022_never_falls_back_to_initialize() {
    // Case 1: -32022 advertises another modern version supported by client? Client modern set is ["2026-07-28"];
    // use data.supported ["2026-07-28"] to verify retry modern without initialize, plus ["2099-01-01"] no mutual.
    let fx = FixtureDir::new();
    // Custom fixture mode via protocol pin test: use modern_32022_only_other -> typed error, 0 initialize.
    let err = match StdioClient::connect(
        fx.spec("modern_32022_only_other", "auto"),
        fast_timeouts(),
        safe_base_env(),
    )
    .await
    {
        Err(e) => e,
        Ok(c) => {
            c.close().await.ok();
            panic!("expected UnsupportedProtocolVersion error, got connected client");
        }
    };
    assert!(
        matches!(err, McpError::UnsupportedProtocolVersion { .. }),
        "expected UnsupportedProtocolVersion, got {err:?}"
    );
    assert_eq!(
        event_count(&fx.log_text(), "initialize"),
        0,
        "-32022 modern error MUST NOT fall back to initialize"
    );

    // Pinned modern 2026-07-28 on server/discover timeout/other error does NOT silently fall back.
    let fx2 = FixtureDir::new();
    let mut t2 = fast_timeouts();
    t2.probe = Duration::from_millis(120);
    let pinned_err =
        match StdioClient::connect(fx2.spec("slow_discover", "2026-07-28"), t2, safe_base_env())
            .await
        {
            Err(e) => e,
            Ok(c) => {
                c.close().await.ok();
                panic!("pinned modern must not fall back to legacy initialize on timeout");
            }
        };
    assert!(!pinned_err.to_string().is_empty());
    assert_eq!(event_count(&fx2.log_text(), "initialize"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_probe_process_exit_respawns_once_for_legacy_initialize() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("exit_on_discover", "auto"), fast_timeouts()).await;
    assert!(!client.is_modern());
    assert_eq!(
        event_count(&fx.log_text(), "probe_exit"),
        1,
        "first child exited on discover probe"
    );
    assert_eq!(
        event_count(&fx.log_text(), "initialize"),
        1,
        "fresh respawned child initialized legacy once"
    );
    let starts: Vec<i64> = parse_log_events(&fx.log_text())
        .into_iter()
        .filter(|v| v.get("event").and_then(Value::as_str) == Some("start"))
        .filter_map(|v| v.get("pid").and_then(Value::as_i64))
        .collect();
    assert_eq!(
        starts.len(),
        2,
        "respawn created a second distinct process: {starts:?}"
    );
    assert_ne!(starts[0], starts[1]);
    assert_eq!(
        client
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("list failed: {e}"))
            .len(),
        3
    );
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_pinned_legacy_skips_discover_and_default_timeouts_are_bounded() {
    assert_eq!(StdioTimeouts::default().probe, Duration::from_secs(5));
    assert_eq!(StdioTimeouts::default().call, Duration::from_secs(60));
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("legacy_32601", "legacy"), fast_timeouts()).await;
    assert!(!client.is_modern());
    assert_eq!(
        event_count(&fx.log_text(), "discover"),
        0,
        "pinned legacy never probes server/discover"
    );
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tools_list_pagination_respects_page_cap_and_20_page_termination() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("page_cap", "legacy"), fast_timeouts()).await;
    let tools = client
        .list_tools()
        .await
        .unwrap_or_else(|e| panic!("page_cap list_tools failed: {e}"));
    assert!(
        tools.len() <= 20,
        "page cap stops at 20 pages (got {} tools)",
        tools.len()
    );
    assert_eq!(
        tools.len(),
        20,
        "20 pages of 1 tool each returned exactly 20"
    );
    assert_eq!(
        event_count(&fx.log_text(), "tools_list"),
        20,
        "server received exactly 20 tools/list requests, not more"
    );
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_tools_call_parses_content_iserror_and_refuses_input_required() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("modern", "auto"), fast_timeouts()).await;
    let ok_out = client
        .call_tool("echo", json!({"v": "7"}), None, cancel_pair().1)
        .await
        .unwrap_or_else(|e| panic!("echo failed: {e}"));
    assert!(!ok_out.is_error && ok_out.text.contains("hello-7"));

    let bad_out = client
        .call_tool("bad", json!({}), None, cancel_pair().1)
        .await
        .unwrap_or_else(|e| {
            panic!("bad call should return tool-level isError outcome, got transport error {e}")
        });
    assert!(bad_out.is_error);
    assert_eq!(bad_out.text, "bad input detail");

    for name in ["mrtr", "mrtr_state"] {
        let err = match client
            .call_tool(name, json!({}), None, cancel_pair().1)
            .await
        {
            Err(e) => e,
            Ok(o) => panic!("expected UnsupportedInteraction for {name}, got {o:?}"),
        };
        assert_eq!(err, McpError::UnsupportedInteraction);
        assert_eq!(
            err.to_string(),
            "MCP server requested unsupported input/elicitation interaction"
        );
    }
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stdio_cancel_sends_notifications_cancelled_with_exact_request_id() {
    let fx = FixtureDir::new();
    let client = connect_ok(fx.spec("modern", "auto"), fast_timeouts()).await;
    let (cancel_tx, cancel_rx) = cancel_pair();
    let c2 = client.clone();
    let handle = tokio::spawn(async move {
        c2.call_tool("hang", Value::Null, Some(Duration::from_secs(5)), cancel_rx)
            .await
    });
    fx.wait_log("hang_started").await;
    let events = parse_log_events(&fx.log_text());
    let req_id = events
        .iter()
        .find(|v| v.get("event").and_then(Value::as_str) == Some("tools_call"))
        .and_then(|v| v.get("id"))
        .and_then(Value::as_u64)
        .unwrap_or_else(|| {
            panic!(
                "tools_call event with numeric id missing in log: {}",
                fx.log_text()
            )
        });

    cancel_tx
        .send(true)
        .unwrap_or_else(|_| panic!("send cancel signal failed"));
    let res = tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .unwrap_or_else(|_| panic!("hanging call task did not finish within 2s after cancel"))
        .unwrap_or_else(|e| panic!("call join task failed: {e}"));
    assert_eq!(
        res.err(),
        Some(McpError::Cancelled),
        "cancelled call returns McpError::Cancelled"
    );

    // Fixture must receive notifications/cancelled with exact requestId.
    let needle = format!("\"requestId\": {req_id}");
    fx.wait_log(&needle).await;
    assert!(fx.log_text().contains("\"event\": \"cancel\"") && fx.log_text().contains(&needle));
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

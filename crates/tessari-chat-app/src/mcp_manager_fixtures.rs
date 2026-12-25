//! Loopback fixtures for `McpManager` tests: Python stdio MCP server and combined OAuth AS + MCP HTTP server.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::Value;

pub const MGR_PY: &str = r#"import json, os, select, subprocess, sys

MODE = sys.argv[1]
LOG = sys.argv[2]

def log(ev, **kw):
    d = {"event": ev}
    d.update(kw)
    with open(LOG, "a", encoding="utf-8") as f:
        f.write(json.dumps(d) + "\n")
        f.flush()

def send(obj):
    sys.stdout.buffer.write((json.dumps(obj) + "\n").encode())
    sys.stdout.buffer.flush()

def send_err(i, code, msg):
    send({"jsonrpc": "2.0", "id": i, "error": {"code": code, "message": msg}})

log("start", pid=os.getpid())
if MODE == "tree":
    gc_code = "import os,select,sys; open(sys.argv[1],'a').write('GC_PID=' + str(os.getpid()) + chr(10)); select.select([],[],[],60)"
    subprocess.Popen([sys.executable, "-u", "-c", gc_code, LOG])
    log("tree_ready")

TOOLS = [{"name": "t" + str(i), "inputSchema": {"type": "object"}} for i in range(3)]
state = {"initialized": MODE != "healthy_modern"}

while True:
    line = sys.stdin.buffer.readline()
    if not line:
        break
    try:
        m = json.loads(line.decode("utf-8"))
    except Exception:
        continue
    method = m.get("method")
    rid = m.get("id")
    params = m.get("params") or {}
    if method == "notifications/initialized":
        state["initialized"] = True
        log("initialized")
        continue
    if method == "notifications/cancelled":
        log("cancel", requestId=params.get("requestId"))
        continue
    if rid is None:
        continue
    if method == "server/discover":
        log("discover")
        if MODE == "legacy_32601":
            send_err(rid, -32601, "no discover")
            continue
        send({"jsonrpc": "2.0", "id": rid, "result": {"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}})
        continue
    if method == "initialize":
        log("initialize")
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "m", "version": "1"}}})
        continue
    if method == "ping":
        log("ping")
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
        continue
    if method == "tools/list":
        log("tools_list")
        if MODE == "stderr_fail":
            sys.stderr.write("DIAG_FAIL token=" + os.environ.get("MY_SECRET", "") + " MARKER_STDERR_END\n")
            sys.stderr.flush()
            os._exit(1)
        if MODE == "hang_tools":
            continue
        send({"jsonrpc": "2.0", "id": rid, "result": {"tools": TOOLS}})
        continue
    if method == "tools/call":
        log("tools_call", name=params.get("name"))
        val = str(params.get("arguments", {}).get("v", ""))
        send({"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": "ok-" + val}]}})
        continue
    send_err(rid, -32601, "unknown")
"#;

static DIR_N: AtomicU64 = AtomicU64::new(1);

pub struct PyDir {
    pub dir: PathBuf,
    pub script: PathBuf,
    pub log: PathBuf,
}

impl PyDir {
    pub fn new() -> Self {
        let n = DIR_N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mcp-mgr-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("mkdir failed: {e}"));
        let script = dir.join("fixture.py");
        std::fs::write(&script, MGR_PY).unwrap_or_else(|e| panic!("write py failed: {e}"));
        let log = dir.join("events.log");
        std::fs::write(&log, b"").unwrap_or_else(|e| panic!("touch log failed: {e}"));
        Self { dir, script, log }
    }

    pub fn draft_stdio(&self, mode: &str, enabled: bool) -> tessari_chat_types::McpServerDraft {
        tessari_chat_types::McpServerDraft {
            name: format!("py-{mode}-{}", DIR_N.fetch_add(1, Ordering::Relaxed)),
            transport: tessari_chat_types::McpTransport::Stdio,
            command: Some(python_bin()),
            args: vec![
                "-u".to_string(),
                self.script.to_string_lossy().into_owned(),
                mode.to_string(),
                self.log.to_string_lossy().into_owned(),
            ],
            cwd: None,
            env: std::collections::BTreeMap::new(),
            url: None,
            headers: std::collections::BTreeMap::new(),
            enabled,
            auth_mode: tessari_chat_types::McpAuthMode::None,
            oauth_config: Default::default(),
            protocol: "auto".to_string(),
            timeout_ms: None,
        }
    }
}

impl Drop for PyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn python_bin() -> String {
    if let Some(paths) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&paths) {
            let c = p.join("python3");
            if c.is_file() {
                return c.to_string_lossy().into_owned();
            }
        }
    }
    "/usr/bin/python3".to_string()
}

pub fn log_text(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

pub fn event_count(log: &str, ev: &str) -> usize {
    log.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("event").and_then(Value::as_str) == Some(ev))
        .count()
}

pub fn first_pid(log: &str) -> Option<i32> {
    for l in log.lines() {
        if let Ok(v) = serde_json::from_str::<Value>(l) {
            if v.get("event").and_then(Value::as_str) == Some("start") {
                return v
                    .get("pid")
                    .and_then(Value::as_i64)
                    .and_then(|n| i32::try_from(n).ok());
            }
        }
    }
    None
}

pub fn gc_pid_from_log(log: &str) -> Option<i32> {
    log.lines()
        .find(|l| l.starts_with("GC_PID="))
        .and_then(|l| l.trim_start_matches("GC_PID=").trim().parse().ok())
}

pub fn pid_gone(pid: i32) -> bool {
    let out = std::process::Command::new("/bin/ps")
        .arg("-p")
        .arg(pid.to_string())
        .arg("-o")
        .arg("stat=")
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().is_empty(),
        Err(_) => true,
    }
}

pub async fn wait_until<F>(label: &str, mut pred: F)
where
    F: FnMut() -> bool,
{
    let fut = async {
        let mut iv = tokio::time::interval(Duration::from_millis(15));
        loop {
            if pred() {
                break;
            }
            iv.tick().await;
        }
    };
    if tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .is_err()
    {
        panic!("timed out waiting for condition: {label}");
    }
}

pub async fn wait_pid_gone(pid: i32) {
    wait_until(&format!("pid {pid} gone"), || pid_gone(pid)).await;
}

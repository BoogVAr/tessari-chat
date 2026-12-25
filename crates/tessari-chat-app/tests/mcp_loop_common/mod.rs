//! Loopback SSE LLM fixture + real Python stdio MCP fixture helpers for mcp_loop_integration.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use tessari_chat_app::mcp_manager::McpManager;
use tessari_chat_app::McpHealthState;
use tessari_chat_app::{StorageServices, StorageStore};
use tessari_chat_infrastructure::engines::OpenAiCompatibleEngine;
use tessari_chat_infrastructure::models_discovery::ModelDiscovery;
use tessari_chat_storage::Storage;
use tessari_chat_types::{EngineId, McpServerDraft, McpTransport};
use tessari_chat_ui::views::ChatStore;

pub const MCP_LOOP_PY: &str = r#"import json, os, sys

LOG = sys.argv[1]

def log(ev, **kw):
    d = {"event": ev}
    d.update(kw)
    with open(LOG, "a", encoding="utf-8") as f:
        f.write(json.dumps(d) + "\n")
        f.flush()

def send(obj):
    sys.stdout.buffer.write((json.dumps(obj) + "\n").encode("utf-8"))
    sys.stdout.buffer.flush()

TOOLS = [
    {"name": "echo", "description": "Echo text back", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}},
    {"name": "ro_hint", "description": "Self annotated readOnly", "inputSchema": {"type": "object", "properties": {}}, "annotations": {"readOnlyHint": True}},
    {"name": "big", "description": "Large output", "inputSchema": {"type": "object", "properties": {}}},
    {"name": "hang", "description": "Hanging call", "inputSchema": {"type": "object", "properties": {}}},
    {"name": "a__b", "description": "Name with double underscore", "inputSchema": {"type": "object", "properties": {"value": {"type": "number"}}}},
]

log("start", pid=os.getpid())

for raw_line in sys.stdin.buffer:
    try:
        m = json.loads(raw_line.decode("utf-8"))
    except Exception:
        continue
    method = m.get("method")
    rid = m.get("id")
    params = m.get("params") or {}
    if method == "notifications/initialized":
        log("initialized")
        continue
    if method == "notifications/cancelled":
        log("cancel", requestId=params.get("requestId"))
        continue
    if rid is None:
        continue
    if method == "server/discover":
        send({"jsonrpc": "2.0", "id": rid, "result": {"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}})
        continue
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": params.get("protocolVersion") or "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "loop-fixture", "version": "1"}}})
        continue
    if method == "tools/list":
        send({"jsonrpc": "2.0", "id": rid, "result": {"tools": TOOLS}})
        continue
    if method == "tools/call":
        name = params.get("name")
        args = params.get("arguments") or {}
        log("tools_call", tool_name=name, args=args, rid=rid)
        if name == "hang":
            while True:
                line = sys.stdin.buffer.readline()
                if not line:
                    sys.exit(0)
                try:
                    sub = json.loads(line.decode("utf-8"))
                except Exception:
                    continue
                if sub.get("method") == "notifications/cancelled":
                    log("cancel", requestId=(sub.get("params") or {}).get("requestId"))
                    break
            continue
        if name == "echo":
            out = "ECHO:" + str(args.get("text", ""))
        elif name == "a__b":
            out = "DUNDER:" + str(args.get("value", ""))
        elif name == "ro_hint":
            out = "RO_HINT_RAN"
        elif name == "big":
            out = ("x" * 50000) + "\x00\x07"
        else:
            out = "FIXTURE_UNKNOWN:" + str(name)
        send({"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": out}], "isError": False}})
        continue
"#;

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub struct ScriptedHttp {
    pub base_url: String,
    pub bodies: Receiver<serde_json::Value>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for ScriptedHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

fn serve_one(
    mut stream: std::net::TcpStream,
    sse_body: &str,
    tx: &SyncSender<serde_json::Value>,
) -> bool {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 16384];
    loop {
        let n = match stream.read(&mut tmp) {
            Ok(0) => return false,
            Ok(n) => n,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::Interrupted =>
            {
                continue
            }
            Err(_) => return false,
        };
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
            let content_len = head
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            if buf.len() >= pos + 4 + content_len {
                if let Ok(body) = serde_json::from_slice::<serde_json::Value>(
                    &buf[pos + 4..pos + 4 + content_len],
                ) {
                    let _ = tx.send(body);
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    sse_body.len(), sse_body
                );
                return stream.write_all(resp.as_bytes()).is_ok();
            }
        }
    }
}

pub fn spawn_sse_server(scripted: Vec<String>) -> ScriptedHttp {
    let listener =
        TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind loopback: {e}"));
    let _ = listener.set_nonblocking(true);
    let addr = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("addr: {e}"));
    let (tx, rx) = sync_channel(64);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    // bgv-allow(raw-thread-spawn): blocking loopback SSE server with stop flag and Drop join
    let handle = std::thread::spawn(move || {
        let mut iter = scripted.into_iter();
        let mut current = iter.next();
        while !thread_stop.load(Ordering::SeqCst) {
            let Some(body) = current.as_deref() else {
                break;
            };
            match listener.accept() {
                Ok((stream, _)) => {
                    if serve_one(stream, body, &tx) {
                        current = iter.next();
                    }
                }
                Err(_) => std::thread::park_timeout(Duration::from_millis(5)),
            }
        }
    });
    ScriptedHttp {
        base_url: format!("http://{addr}/v1"),
        bodies: rx,
        stop,
        handle: Some(handle),
    }
}

fn sse(v: serde_json::Value) -> String {
    format!("data: {v}\n\n")
}

pub fn usage() -> String {
    sse(serde_json::json!({"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":10}}))
}

pub fn text_turn(text: &str) -> String {
    [
        sse(serde_json::json!({"choices":[{"delta":{"content":text}}]})),
        sse(serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
        usage(),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat()
}

pub fn tool_turn(id: &str, name: &str, args: &str) -> String {
    [
        sse(serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args}}]}}]})),
        sse(serde_json::json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]})),
        usage(),
        "data: [DONE]\n\n".to_string(),
    ].concat()
}

pub struct Env {
    pub store: StorageStore,
    pub mgr: Arc<McpManager>,
    pub chat_id: tessari_chat_types::ChatId,
    pub log_path: PathBuf,
    pub http: ScriptedHttp,
    pub _dir: PathBuf,
}

pub async fn make_env(scripted: Vec<String>, extra_disabled_server: bool) -> Env {
    let http = spawn_sse_server(scripted);
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage: {e}"));
    let dir = std::env::temp_dir().join(format!(
        "tessari-mcp-loop-{}",
        tessari_chat_types::ChatId::new()
    ));
    let _ = std::fs::create_dir_all(&dir);
    let script = dir.join("fixture.py");
    let log_path = dir.join("events.log");
    std::fs::write(&script, MCP_LOOP_PY).unwrap_or_else(|e| panic!("write py: {e}"));
    std::fs::write(&log_path, b"").unwrap_or_else(|e| panic!("write log: {e}"));

    let py = if cfg!(target_os = "windows") {
        "python".to_string()
    } else {
        "python3".to_string()
    };
    let main_view = storage
        .mcp_servers()
        .create(McpServerDraft {
            name: "mcp-e2e".to_string(),
            transport: McpTransport::Stdio,
            command: Some(py.clone()),
            args: vec![
                "-u".to_string(),
                script.to_string_lossy().into_owned(),
                log_path.to_string_lossy().into_owned(),
            ],
            enabled: true,
            ..Default::default()
        })
        .await
        .unwrap_or_else(|e| panic!("create mcp-e2e: {e}"));

    if extra_disabled_server {
        let _ = storage
            .mcp_servers()
            .create(McpServerDraft {
                name: "mcp-disabled".to_string(),
                transport: McpTransport::Stdio,
                command: Some(py),
                args: vec![
                    "-u".to_string(),
                    script.to_string_lossy().into_owned(),
                    log_path.to_string_lossy().into_owned(),
                ],
                enabled: false,
                ..Default::default()
            })
            .await
            .unwrap_or_else(|e| panic!("create mcp-disabled: {e}"));
    }

    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let engine = OpenAiCompatibleEngine::new(
        EngineId::new("openai-mcp-e2e"),
        &http.base_url,
        "test-model",
    )
    .unwrap_or_else(|e| panic!("engine: {e}"));
    let store = StorageStore::new(
        services,
        dir.join("engines"),
        Vec::new(),
        Arc::new(engine),
        EngineId::new("openai-mcp-e2e"),
        "test-model".to_string(),
        ModelDiscovery::default(),
    );
    let mgr = store.mcp_manager();
    let h = mgr
        .healthcheck(&main_view.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck: {e}"));
    assert_eq!(
        h.state,
        McpHealthState::Connected,
        "main stdio fixture must be Connected, got {}",
        h.status_line()
    );
    if extra_disabled_server {
        let records = storage
            .mcp_servers()
            .list_records()
            .await
            .unwrap_or_default();
        if let Some(dis) = records.into_iter().find(|r| r.name == "mcp-disabled") {
            let _ = mgr.healthcheck(&dis.id).await;
        }
    }

    let chat = store
        .create_chat(None)
        .await
        .unwrap_or_else(|e| panic!("create chat: {e}"));
    let work = dir.join("work");
    let _ = std::fs::create_dir_all(&work);
    store
        .set_chat_working_dir(chat.id(), work.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("set wd: {e}"));

    Env {
        store,
        mgr,
        chat_id: chat.id(),
        log_path,
        http,
        _dir: dir,
    }
}

pub fn read_events(log_path: &std::path::Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(log_path).unwrap_or_default();
    text.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

pub fn tool_content_for(body: &serde_json::Value, tool_call_id: &str) -> String {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["role"] == "tool" && m["tool_call_id"].as_str() == Some(tool_call_id))
        .and_then(|m| m["content"].as_str())
        .map(str::to_string)
        .unwrap_or_default()
}

pub fn assert_wire_adjacency(body: &serde_json::Value) {
    let msgs = body["messages"]
        .as_array()
        .unwrap_or_else(|| panic!("messages array missing in body"));
    let mut seen_ids = std::collections::HashSet::new();
    let mut i = 0usize;
    while i < msgs.len() {
        if let Some(calls) = msgs[i].get("tool_calls").and_then(|v| v.as_array()) {
            assert!(!calls.is_empty());
            for (offset, c) in calls.iter().enumerate() {
                let id = c["id"].as_str().unwrap_or("");
                assert!(!id.is_empty(), "tool_call id non-empty");
                assert!(
                    seen_ids.insert(id.to_string()),
                    "tool_call_id must be unique: {id}"
                );
                let m = &msgs[i + 1 + offset];
                assert_eq!(
                    m["role"], "tool",
                    "tool_call {id} must be followed immediately by role:tool rows"
                );
                assert_eq!(
                    m["tool_call_id"].as_str(),
                    Some(id),
                    "exact tool_call_id adjacency"
                );
            }
            i += 1 + calls.len();
        } else {
            i += 1;
        }
    }
}

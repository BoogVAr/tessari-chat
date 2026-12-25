//! End-to-end agent-loop integration tests for `draw_table` over real loopback SSE
//! and in-memory TessariKV (no mocks of the loop itself, no external network).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use futures::StreamExt;
use tessari_chat_app::{StorageServices, StorageStore};
use tessari_chat_core::chats::Role;
use tessari_chat_infrastructure::engines::OpenAiCompatibleEngine;
use tessari_chat_infrastructure::models_discovery::ModelDiscovery;
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;
use tessari_chat_ui::views::ChatStore;
use tessari_chat_ui::{ComposerEffort, ComposerMode};

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

struct ScriptedHttp {
    base_url: String,
    bodies: Receiver<serde_json::Value>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ScriptedHttp {
    fn finish(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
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
                    sse_body.len(),
                    sse_body
                );
                return stream.write_all(resp.as_bytes()).is_ok();
            }
        }
    }
}

fn spawn_server(scripted: Vec<String>) -> ScriptedHttp {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let addr = listener.local_addr().expect("addr");
    let (tx, rx) = sync_channel(64);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    // bgv-allow(raw-thread-spawn): blocking loopback HTTP test server with stop flag and join on Drop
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

fn usage() -> String {
    sse(serde_json::json!({"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":10}}))
}

fn text_turn(text: &str) -> String {
    [
        sse(serde_json::json!({"choices":[{"delta":{"content":text}}]})),
        sse(serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
        usage(),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat()
}

fn tool_turn(id: &str, name: &str, args: &str) -> String {
    [
        sse(serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args}}]}}]})),
        sse(serde_json::json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]})),
        usage(),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat()
}

async fn run_rounds(
    mode: ComposerMode,
    label: &str,
) -> (
    Vec<serde_json::Value>,
    Vec<tessari_chat_core::chats::ChatMessage>,
    PathBuf,
) {
    let args_json =
        r#"{"title":"Metrics","columns":["Name","Count"],"rows":[["alpha",5],["beta",12]]}"#;
    let scripted = vec![
        tool_turn("call_dt", "draw_table", args_json),
        text_turn("Table shown."),
    ];
    let server = spawn_server(scripted);

    let storage = Storage::in_memory().await.expect("in-memory storage");
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let root_dir = std::env::temp_dir().join(format!(
        "tessari-draw-table-e2e-{label}-{}",
        tessari_chat_types::ChatId::new()
    ));
    let _ = std::fs::remove_dir_all(&root_dir);
    std::fs::create_dir_all(&root_dir).expect("create temp root");
    let work_dir = root_dir.join("work");
    std::fs::create_dir_all(&work_dir).expect("create work dir");

    let engine =
        OpenAiCompatibleEngine::new(EngineId::new("openai-e2e"), &server.base_url, "test-model")
            .expect("engine");
    let store = StorageStore::new(
        services,
        root_dir.join("engines"),
        Vec::new(),
        Arc::new(engine),
        EngineId::new("openai-e2e"),
        "test-model".to_string(),
        ModelDiscovery::default(),
    );
    let chat = store.create_chat(None).await.expect("create chat");
    store
        .set_chat_working_dir(chat.id(), work_dir.to_string_lossy().into_owned())
        .await
        .expect("set working dir");

    let stream = store.stream_reply(
        chat.id(),
        "Draw a small table".to_string(),
        Vec::new(),
        mode,
        ComposerEffort::High,
        None,
    );
    let events = tokio::time::timeout(Duration::from_secs(20), stream.collect::<Vec<_>>())
        .await
        .expect("stream_reply finishes within 20s");
    assert!(
        events.iter().all(Result::is_ok),
        "stream errors: {events:?}"
    );

    let bodies: Vec<serde_json::Value> = server.bodies.try_iter().collect();
    server.finish();
    let msgs = store
        .load_chats()
        .await
        .expect("load chats")
        .into_iter()
        .find(|c: &tessari_chat_core::chats::Chat| c.id() == chat.id())
        .expect("chat found")
        .messages()
        .to_vec();
    (bodies, msgs, root_dir)
}

#[tokio::test]
async fn agent_loop_auto_executes_draw_table_end_to_end() {
    let (bodies, msgs, root) = run_rounds(ComposerMode::Auto, "auto").await;
    assert_eq!(bodies.len(), 2, "expected 2 model rounds, got {bodies:?}");

    let tools_r1 = bodies[0]["tools"]
        .as_array()
        .expect("tools offered on wire");
    assert!(
        tools_r1
            .iter()
            .any(|t| t["function"]["name"] == "draw_table"),
        "draw_table schema must be sent to model"
    );

    let m2 = bodies[1]["messages"].as_array().expect("round 2 messages");
    let tool_msg = m2
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("tool result message in round 2 wire");
    let content = tool_msg["content"].as_str().expect("tool content string");
    assert!(
        content.contains("Table drawn"),
        "real draw_table confirmation expected, got {content:?}"
    );
    assert!(
        content.contains("2 rows") && content.contains("2 columns"),
        "confirmation counts: {content}"
    );
    assert!(
        !content.contains("unknown tool"),
        "draw_table hit unknown tool branch: {content}"
    );

    let roles: Vec<Role> = msgs.iter().map(|m| m.role()).collect();
    assert_eq!(
        roles,
        [Role::User, Role::Assistant, Role::System, Role::Assistant],
        "persisted roles: {roles:?}"
    );
    assert!(
        msgs[2].content().contains("Table drawn"),
        "persisted tool row content: {}",
        msgs[2].content()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn agent_loop_read_only_offers_24_and_runs_draw_table_without_approval() {
    let (bodies, _msgs, root) = run_rounds(ComposerMode::ReadOnly, "ro").await;
    assert_eq!(
        bodies.len(),
        2,
        "read-only draw_table must run without approval stall"
    );

    let tools_r1 = bodies[0]["tools"]
        .as_array()
        .expect("tools offered on wire");
    assert_eq!(
        tools_r1.len(),
        24,
        "Read only must offer exactly 24 tools on wire"
    );
    assert!(tools_r1
        .iter()
        .any(|t| t["function"]["name"] == "draw_table"));
    assert!(!tools_r1.iter().any(|t| t["function"]["name"] == "bash"));

    let m2 = bodies[1]["messages"].as_array().expect("round 2 messages");
    let tool_msg = m2
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("tool result in round 2");
    let content = tool_msg["content"].as_str().expect("tool content string");
    assert!(
        content.contains("Table drawn"),
        "read-only draw_table execution output: {content:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

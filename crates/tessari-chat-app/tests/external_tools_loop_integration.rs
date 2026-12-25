//! End-to-end agent-loop tests for `NotebookEdit` and `ReportFindings` over loopback SSE
//! and in-memory TessariKV (external model HTTP mocked on 127.0.0.1 only; tool execution is real).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use futures::StreamExt;
use serde_json::{json, Value};
use tessari_chat_app::{StorageServices, StorageStore};
use tessari_chat_core::chats::Role;
use tessari_chat_infrastructure::engines::OpenAiCompatibleEngine;
use tessari_chat_infrastructure::models_discovery::ModelDiscovery;
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;
use tessari_chat_ui::views::ChatStore;
use tessari_chat_ui::{ComposerEffort, ComposerMode};

fn must<T, E: std::fmt::Debug>(r: Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("unexpected Err: {e:?}"),
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

struct ScriptedHttp {
    base_url: String,
    bodies: Receiver<Value>,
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

fn serve_one(mut stream: std::net::TcpStream, sse_body: &str, tx: &SyncSender<Value>) -> bool {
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
                if let Ok(body) =
                    serde_json::from_slice::<Value>(&buf[pos + 4..pos + 4 + content_len])
                {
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
    let listener = must(TcpListener::bind("127.0.0.1:0"));
    must(listener.set_nonblocking(true));
    let addr = must(listener.local_addr());
    let (tx, rx) = sync_channel(64);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    // bgv-allow(raw-thread-spawn): blocking loopback HTTP test server with stop flag and join on Drop (blocking socket I/O, not CPU data parallelism)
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

fn sse(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn usage() -> String {
    sse(json!({"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":10}}))
}

fn text_turn(text: &str) -> String {
    [
        sse(json!({"choices":[{"delta":{"content":text}}]})),
        sse(json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
        usage(),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat()
}

fn tool_turn(id: &str, name: &str, args: &str) -> String {
    [
        sse(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args}}]}}]})),
        sse(json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]})),
        usage(),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat()
}

async fn run_loop(
    mode: ComposerMode,
    label: &str,
    prompt: &str,
    scripted: Vec<String>,
    setup_nb: bool,
) -> (
    Vec<Value>,
    Vec<tessari_chat_core::chats::ChatMessage>,
    PathBuf,
) {
    let server = spawn_server(scripted);
    let storage = must(Storage::in_memory().await);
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
        "tessari-ext-tools-e2e-{label}-{}",
        tessari_chat_types::ChatId::new()
    ));
    let _ = std::fs::remove_dir_all(&root_dir);
    must(std::fs::create_dir_all(&root_dir));
    let work_dir = root_dir.join("work");
    must(std::fs::create_dir_all(&work_dir));
    if setup_nb {
        let nb = json!({
            "nbformat": 4, "nbformat_minor": 5, "metadata": {},
            "cells": [{
                "cell_type": "code", "id": "cell-a", "metadata": {},
                "source": "print(0)\n", "execution_count": 2,
                "outputs": [{"output_type":"stream","name":"stdout","text":"0\n"}]
            }]
        });
        must(std::fs::write(
            work_dir.join("nb.ipynb"),
            serde_json::to_string_pretty(&nb).unwrap_or_default(),
        ));
    }

    let engine = must(OpenAiCompatibleEngine::new(
        EngineId::new("openai-e2e"),
        &server.base_url,
        "test-model",
    ));
    let store = StorageStore::new(
        services,
        root_dir.join("engines"),
        Vec::new(),
        Arc::new(engine),
        EngineId::new("openai-e2e"),
        "test-model".to_string(),
        ModelDiscovery::default(),
    );
    let chat = must(store.create_chat(None).await);
    must(
        store
            .set_chat_working_dir(chat.id(), work_dir.to_string_lossy().into_owned())
            .await,
    );

    let stream = store.stream_reply(
        chat.id(),
        prompt.to_string(),
        Vec::new(),
        mode,
        ComposerEffort::High,
        None,
    );
    let events =
        must(tokio::time::timeout(Duration::from_secs(20), stream.collect::<Vec<_>>()).await);
    assert!(
        events.iter().all(Result::is_ok),
        "stream errors: {events:?}"
    );

    let bodies: Vec<Value> = server.bodies.try_iter().collect();
    server.finish();
    let msgs = must(store.load_chats().await)
        .into_iter()
        .find(|c: &tessari_chat_core::chats::Chat| c.id() == chat.id())
        .map(|c| c.messages().to_vec())
        .unwrap_or_default();
    (bodies, msgs, work_dir)
}

fn tool_contents(bodies: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for b in bodies {
        if let Some(ms) = b["messages"].as_array() {
            for m in ms {
                if m["role"] == "tool" {
                    if let Some(s) = m["content"].as_str() {
                        out.push(s.to_string());
                    }
                }
            }
        }
    }
    out
}

#[tokio::test]
async fn agent_loop_auto_runs_notebook_edit_and_report_findings_on_disk() {
    let args_nb = json!({
        "notebook_path": "nb.ipynb", "cell_id": "cell-a", "new_source": "print(42)\n"
    })
    .to_string();
    let args_rf = json!({
        "level": "high",
        "findings": [{
            "file": "src/lib.rs", "line": 12, "summary": "checked addition missing",
            "failure_scenario": "u64 overflow wraps in release", "severity": "important"
        }]
    })
    .to_string();
    let scripted = vec![
        tool_turn("call_nb", "NotebookEdit", &args_nb),
        tool_turn("call_rf", "ReportFindings", &args_rf),
        text_turn("Updated notebook and reported review."),
    ];
    let (bodies, msgs, work_dir) = run_loop(
        ComposerMode::Auto,
        "auto",
        "Call NotebookEdit on nb.ipynb and then ReportFindings for code review findings",
        scripted,
        true,
    )
    .await;
    assert_eq!(bodies.len(), 3, "3 model rounds expected, got {bodies:?}");

    let tools_r1 = bodies[0]["tools"].as_array().cloned().unwrap_or_default();
    let names_r1: Vec<&str> = tools_r1
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(
        names_r1.contains(&"NotebookEdit"),
        "wire offers NotebookEdit: {names_r1:?}"
    );
    assert!(
        names_r1.contains(&"ReportFindings"),
        "wire offers ReportFindings: {names_r1:?}"
    );

    let tcs = tool_contents(&bodies);
    assert!(
        tcs.iter().all(|t| !t.contains("unknown tool")),
        "unknown tool in results: {tcs:?}"
    );
    assert!(
        tcs.iter()
            .any(|t| t.contains("replace") || t.contains("NotebookEdit")),
        "NotebookEdit result present in tool rows: {tcs:?}"
    );
    assert!(
        tcs.iter().any(|t| t.contains("count")),
        "ReportFindings count result present in tool rows: {tcs:?}"
    );

    let raw = must(std::fs::read_to_string(work_dir.join("nb.ipynb")));
    let nb: Value = must(serde_json::from_str(&raw));
    let cells = nb["cells"].as_array().cloned().unwrap_or_default();
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0]["source"], json!("print(42)\n"));
    assert!(cells[0]["execution_count"].is_null());
    assert_eq!(cells[0]["outputs"], json!([]));

    let roles: Vec<Role> = msgs.iter().map(|m| m.role()).collect();
    assert_eq!(
        roles,
        [
            Role::User,
            Role::Assistant,
            Role::System,
            Role::Assistant,
            Role::System,
            Role::Assistant
        ],
        "persisted roles with 2 tool rows: {roles:?}"
    );
    let parent_dir = work_dir.parent().unwrap_or(Path::new("/tmp")).to_path_buf();
    let _ = std::fs::remove_dir_all(parent_dir);
}

#[tokio::test]
async fn agent_loop_read_only_offers_24_and_runs_report_findings_not_notebook_edit() {
    let args_rf = json!({"findings": []}).to_string();
    let scripted = vec![
        tool_turn("call_rf_ro", "ReportFindings", &args_rf),
        text_turn("No findings survived."),
    ];
    let (bodies, _msgs, work_dir) = run_loop(
        ComposerMode::ReadOnly,
        "ro",
        "Report code review findings with ReportFindings",
        scripted,
        false,
    )
    .await;
    assert_eq!(
        bodies.len(),
        2,
        "read-only ReportFindings runs without approval stall"
    );

    let tools_r1 = bodies[0]["tools"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        tools_r1.len(),
        24,
        "Read only offers 23 previous read-only + ReportFindings = 24"
    );
    let names: Vec<&str> = tools_r1
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(names.contains(&"ReportFindings"));
    assert!(names.contains(&"draw_table"));
    assert!(
        !names.contains(&"NotebookEdit"),
        "write NotebookEdit omitted on ReadOnly wire"
    );
    assert!(!names.contains(&"write") && !names.contains(&"bash"));

    let tcs = tool_contents(&bodies);
    assert!(
        tcs.iter().any(|t| t.contains("count")),
        "tool result has count: {tcs:?}"
    );
    let parent_dir = work_dir.parent().unwrap_or(Path::new("/tmp")).to_path_buf();
    let _ = std::fs::remove_dir_all(parent_dir);
}

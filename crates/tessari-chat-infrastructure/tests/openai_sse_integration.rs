//! Loopback HTTP/SSE integration tests for OpenAiCompatibleEngine against
//! Strata-shaped SSE responses (no real model server or external network).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver};
use std::thread::JoinHandle;
use std::time::Duration;

use futures::StreamExt;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent, ToolSpec};
use tessari_chat_types::{ChatId, EngineId, MessageId};

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

struct MockServer {
    base_url: String,
    body_rx: Receiver<serde_json::Value>,
    handle: JoinHandle<()>,
}

// A dedicated std::thread is used because this mock server performs blocking
// socket I/O (accept/read/write); rayon M11 explicitly excludes I/O-bound waits.
fn spawn_sse_server(sse_body: String) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let (tx, rx) = channel();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buf = Vec::new();
        let mut tmp = [0u8; 8192];
        loop {
            let n = stream.read(&mut tmp).expect("read request");
            assert!(n > 0, "client closed before request headers");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
                let content_len = head
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                let body_start = pos + 4;
                while buf.len() < body_start + content_len {
                    let n = stream.read(&mut tmp).expect("read body");
                    assert!(n > 0, "client closed mid body");
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body: serde_json::Value =
                    serde_json::from_slice(&buf[body_start..body_start + content_len])
                        .expect("request body is JSON");
                let _ = tx.send(body);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse_body.len(),
                    sse_body
                );
                stream.write_all(response.as_bytes()).expect("write SSE");
                stream.flush().ok();
                return;
            }
        }
    });
    MockServer {
        base_url: format!("http://{addr}/v1"),
        body_rx: rx,
        handle,
    }
}

async fn run_stream(
    base_url: &str,
    messages: Vec<ChatMessage>,
    tools: Vec<ToolSpec>,
    thinking_off: bool,
) -> Vec<Result<EngineEvent, String>> {
    let engine = tessari_chat_infrastructure::engines::OpenAiCompatibleEngine::new(
        EngineId::new("test-openai"),
        base_url,
        "test-model",
    )
    .expect("engine");
    let request = ChatRequest::new(
        ChatId::new(),
        EngineId::new("test-openai"),
        messages,
        "test-model",
    )
    .expect("request")
    .with_tools(tools)
    .with_thinking_off(thinking_off);
    let stream = engine.stream_chat(request);
    let collected = tokio::time::timeout(Duration::from_secs(10), stream.collect::<Vec<_>>())
        .await
        .expect("stream finishes within 10s");
    collected
        .into_iter()
        .map(|item| item.map_err(|e| e.to_string()))
        .collect()
}

fn user(text: &str) -> Vec<ChatMessage> {
    vec![ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        Role::User,
        text.to_string(),
        std::time::SystemTime::now(),
    )
    .expect("message")]
}

fn sse_frame(json: &serde_json::Value) -> String {
    format!("data: {}\n\n", json)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_stream_merges_fragments_and_reads_usage_tail_and_finish_reason() {
    let sse = [
        sse_frame(&serde_json::json!({"choices":[{"delta":{"role":"assistant","content":""}}]})),
        sse_frame(&serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_a","type":"function","function":{"name":"read_","arguments":""}}]}}]})),
        sse_frame(&serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"file","arguments":"{\"path\":"}}]}}]})),
        sse_frame(&serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a.txt\"}"}}]}}]})),
        sse_frame(&serde_json::json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]})),
        sse_frame(&serde_json::json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":11,"completion_tokens_details":{"reasoning_tokens":3}}})),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let server = spawn_sse_server(sse);

    let events = run_stream(&server.base_url, user("go"), Vec::new(), false).await;

    server.handle.join().expect("server thread");
    let calls: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Ok(EngineEvent::ToolCall {
                id,
                name,
                arguments,
            }) => Some((id.as_str(), name.as_str(), arguments.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1, "expected one tool call, got {events:?}");
    assert_eq!(calls[0].0, "call_a");
    assert_eq!(calls[0].1, "read_file");
    let args: serde_json::Value = serde_json::from_str(calls[0].2).expect("args JSON");
    assert_eq!(args["path"], "a.txt");

    let usage_pos = events.iter().position(|e| {
        matches!(
            e,
            Ok(EngineEvent::Usage {
                prompt_tokens: 42,
                ..
            })
        )
    });
    let finish_pos = events.iter().position(
        |e| matches!(e, Ok(EngineEvent::FinishReason { reason }) if reason == "tool_calls"),
    );
    let done_positions: Vec<usize> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| matches!(e, Ok(EngineEvent::Done)).then_some(i))
        .collect();
    assert!(
        usage_pos.is_some(),
        "usage-only tail chunk must be read: {events:?}"
    );
    assert!(
        finish_pos.is_some(),
        "finish_reason event expected: {events:?}"
    );
    assert_eq!(
        done_positions.len(),
        1,
        "exactly one Done expected: {events:?}"
    );
    assert!(usage_pos < finish_pos && finish_pos < done_positions.first().copied());
    assert_eq!(events.last(), Some(&Ok(EngineEvent::Done)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_parallel_tool_calls_without_index_use_position_and_zero_args_become_object() {
    let sse = [
        sse_frame(&serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c0","function":{"name":"list_files"}},{"id":"c1","function":{"name":"get_working_dir"}}]}}]})),
        sse_frame(&serde_json::json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]})),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let server = spawn_sse_server(sse);

    let events = run_stream(&server.base_url, user("go"), Vec::new(), false).await;
    server.handle.join().expect("server thread");

    let calls: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Ok(EngineEvent::ToolCall {
                id,
                name,
                arguments,
            }) => Some((id.as_str(), name.as_str(), arguments.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        calls.len(),
        2,
        "two parallel calls expected, got {events:?}"
    );
    assert_eq!(calls[0], ("c0", "list_files", "{}"));
    assert_eq!(calls[1], ("c1", "get_working_dir", "{}"));
    assert!(!events
        .iter()
        .any(|e| matches!(e, Ok(EngineEvent::UnreadToolCall))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_cut_off_tool_arguments_emit_unread_and_never_emit_tool_call() {
    let sse = [
        sse_frame(&serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c0","function":{"name":"write_file","arguments":"{\"path\":\"a\",\"content\":\"half"}}]}}]})),
        sse_frame(&serde_json::json!({"choices":[{"delta":{},"finish_reason":"length"}]})),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let server = spawn_sse_server(sse);

    let events = run_stream(&server.base_url, user("write"), Vec::new(), false).await;
    server.handle.join().expect("server thread");

    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Ok(EngineEvent::ToolCall { .. }))),
        "cut-off arguments must never surface as an executable ToolCall: {events:?}"
    );
    let unread_count = events
        .iter()
        .filter(|e| matches!(e, Ok(EngineEvent::UnreadToolCall)))
        .count();
    assert_eq!(unread_count, 1, "one UnreadToolCall expected: {events:?}");
    assert!(events
        .iter()
        .any(|e| matches!(e, Ok(EngineEvent::FinishReason { reason }) if reason == "length")));
    assert_eq!(events.last(), Some(&Ok(EngineEvent::Done)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_sse_error_object_surfaces_server_message_and_stops() {
    let sse = [
        sse_frame(&serde_json::json!({"choices":[{"delta":{"content":"partial"}}]})),
        sse_frame(&serde_json::json!({"error":{"type":"server_error","code":500,"message":"backend GPU died mid-stream"}})),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let server = spawn_sse_server(sse);

    let events = run_stream(&server.base_url, user("hi"), Vec::new(), false).await;
    server.handle.join().expect("server thread");

    let errors: Vec<&String> = events.iter().filter_map(|e| e.as_ref().err()).collect();
    assert_eq!(errors.len(), 1, "exactly one error expected: {events:?}");
    assert!(
        errors[0].contains("backend GPU died mid-stream"),
        "error must carry server message, got: {}",
        errors[0]
    );
    assert!(
        !events.iter().any(|e| matches!(e, Ok(EngineEvent::Done))),
        "no synthetic Done after stream error: {events:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_strata_unread_marker_emits_one_unread_tool_call() {
    let sse = [
        sse_frame(&serde_json::json!({"choices":[{"delta":{"content":"Trying <tool_call>"}}]})),
        sse_frame(&serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}],"strata_unread_tool_markup":{"reason":"cut_off","chars":42}})),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let server = spawn_sse_server(sse);

    let events = run_stream(&server.base_url, user("hi"), Vec::new(), false).await;
    server.handle.join().expect("server thread");

    let count = events
        .iter()
        .filter(|e| matches!(e, Ok(EngineEvent::UnreadToolCall)))
        .count();
    assert_eq!(count, 1, "marker must emit one UnreadToolCall: {events:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_thinking_off_sends_chat_template_kwargs_and_tools_typed() {
    let sse = format!(
        "{}data: [DONE]\n\n",
        sse_frame(
            &serde_json::json!({"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]})
        )
    );
    let server = spawn_sse_server(sse);
    let tools = vec![ToolSpec {
        name: "list_files".to_string(),
        description: "Lists files".to_string(),
        parameters_json: r#"{"type":"object","properties":{},"required":[]}"#.to_string(),
    }];

    let events = run_stream(&server.base_url, user("hi"), tools, true).await;
    let body = server
        .body_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("captured request body");
    server.handle.join().expect("server thread");

    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    assert!(body.get("reasoning_effort").is_none());
    assert!(events.iter().all(Result::is_ok), "stream ok: {events:?}");
}

//! Loopback SSE tests for CloudOpenAiEngine streaming, headers, redaction and SSRF guards.

use std::collections::BTreeMap;
use std::time::Duration;

use futures::StreamExt;
use serde_json::{json, Value};
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_core::Result as CoreResult;
use tessari_chat_types::{ChatId, EngineId, MessageId};

use super::cloud_openai::CloudOpenAiEngine;
use super::loopback_testkit::{LoopbackServer, TestReply};

const KEY: &str = "test-key-0001";

fn msg(role: Role, content: &str) -> ChatMessage {
    ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        role,
        content,
        std::time::SystemTime::now(),
    )
    .unwrap_or_else(|e| panic!("msg: {e}"))
}

fn make_engine(base: &str) -> CloudOpenAiEngine {
    CloudOpenAiEngine::new(
        EngineId::new("cloud-o"),
        base.to_string(),
        "bound-model-id".to_string(),
        KEY.to_string(),
        BTreeMap::new(),
        &[],
    )
    .unwrap_or_else(|e| panic!("engine new: {e}"))
}

fn req(model_label: &str) -> ChatRequest {
    let mut r = ChatRequest::new(
        ChatId::new(),
        EngineId::new("cloud-o"),
        vec![msg(Role::User, "hi cloud")],
        model_label,
    )
    .unwrap_or_else(|e| panic!("req: {e}"));
    r.thinking_off = true;
    r
}

async fn collect_all(engine: &CloudOpenAiEngine, r: ChatRequest) -> Vec<CoreResult<EngineEvent>> {
    let fut = async {
        let mut s = engine.stream_chat(r);
        let mut out = Vec::new();
        while let Some(ev) = s.next().await {
            out.push(ev);
            if out.len() > 100 {
                break;
            }
        }
        out
    };
    tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .unwrap_or_else(|_| panic!("stream collection timed out"))
}

fn sse_text(frames: &[Value]) -> String {
    let mut s = String::new();
    for f in frames {
        s.push_str("data: ");
        s.push_str(&f.to_string());
        s.push_str("\n\n");
    }
    s
}

fn ok_chunk(delta: Value, finish: Option<&str>) -> Value {
    json!({
        "id": "c1", "object": "chat.completion.chunk", "created": 1, "model": "bound-model-id",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_paths_headers_bound_model_and_thinking_off() {
    let chunk = ok_chunk(json!({"content": "ok"}), Some("stop")).to_string();
    let body = format!("data: {chunk}\n\ndata: [DONE]\n\n");
    let srv = LoopbackServer::start(move |_| TestReply::text(200, "text/event-stream", &body));
    for suffix in ["/api/v1", "/coding/v1", "/v1"] {
        let eng = make_engine(&srv.url(suffix));
        let events = collect_all(&eng, req("Label / wrong-id")).await;
        assert!(
            events.iter().any(|e| matches!(e, Ok(EngineEvent::Done))),
            "expected Done for {suffix}: {events:?}"
        );
    }
    assert_eq!(srv.count(), 3, "3 POST requests reached loopback");
    let snap = srv.snapshot();
    let paths: Vec<&str> = snap.iter().map(|r| r.path.as_str()).collect();
    assert!(
        paths.contains(&"/api/v1/chat/completions"),
        "paths: {paths:?}"
    );
    assert!(
        paths.contains(&"/coding/v1/chat/completions"),
        "paths: {paths:?}"
    );
    assert!(paths.contains(&"/v1/chat/completions"), "paths: {paths:?}");
    for r in &snap {
        assert_eq!(r.method, "POST");
        assert_eq!(r.header("authorization"), Some("Bearer test-key-0001"));
        assert_eq!(
            r.header("x-api-key"),
            None,
            "OpenAI chat must not send x-api-key"
        );
        let raw = String::from_utf8_lossy(&r.body);
        let v: Value =
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("body json: {e}: {raw}"));
        assert_eq!(
            v.get("model").and_then(Value::as_str),
            Some("bound-model-id"),
            "wire model is bound model_id, never label"
        );
        assert!(
            !raw.contains("chat_template_kwargs")
                && v.get("stream_options")
                    .and_then(|s| s.get("include_usage"))
                    .and_then(Value::as_bool)
                    == Some(true),
            "local-only thinking_off extras omitted while include_usage requested: {raw}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_sse_merges_tool_fragments_and_orders_terminal_events() {
    let stream = sse_text(&[
        ok_chunk(json!({"reasoning_content": "think "}), None),
        ok_chunk(json!({"content": "Hello "}), None),
        ok_chunk(
            json!({"content": "world", "tool_calls": [{"index": 0, "id": "call_9", "function": {"name": "ba", "arguments": "{\"cmd"}}]}),
            None,
        ),
        ok_chunk(
            json!({"tool_calls": [{"index": 0, "function": {"name": "sh", "arguments": "\":\""}}]}),
            None,
        ),
        ok_chunk(
            json!({"tool_calls": [{"index": 0, "function": {"arguments": "ls\"}"}}]}),
            None,
        ),
        json!({"choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 5}}),
        ok_chunk(json!({}), Some("tool_calls")),
    ]) + "data: [DONE]\n\n";
    let srv = LoopbackServer::start(move |_| TestReply::text(200, "text/event-stream", &stream));
    let eng = make_engine(&srv.url("/v1"));
    let events = collect_all(&eng, req("label")).await;

    let text: String = events
        .iter()
        .filter_map(|e| match e {
            Ok(EngineEvent::Token { delta }) => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello world");
    let reasoning: String = events
        .iter()
        .filter_map(|e| match e {
            Ok(EngineEvent::Reasoning { delta }) => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasoning, "think ");

    let tool_calls: Vec<(&str, &str, &str)> = events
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
        tool_calls,
        vec![("call_9", "bash", "{\"cmd\":\"ls\"}")],
        "fragments merged once by index"
    );

    let usage: Vec<(u64, u64)> = events
        .iter()
        .filter_map(|e| match e {
            Ok(EngineEvent::Usage {
                prompt_tokens,
                completion_tokens,
                ..
            }) => Some((*prompt_tokens, *completion_tokens)),
            _ => None,
        })
        .collect();
    assert_eq!(usage, vec![(10, 5)]);

    let done_positions: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Ok(EngineEvent::Done)))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        done_positions,
        vec![events.len().saturating_sub(1)],
        "Done emitted exactly once and last: {events:?}"
    );
    let fin_idx = events
        .iter()
        .position(
            |e| matches!(e, Ok(EngineEvent::FinishReason { reason }) if reason == "tool_calls"),
        )
        .unwrap_or_else(|| panic!("FinishReason tool_calls missing: {events:?}"));
    let tc_idx = events
        .iter()
        .position(|e| matches!(e, Ok(EngineEvent::ToolCall { .. })))
        .unwrap_or_else(|| panic!("ToolCall missing"));
    assert!(
        tc_idx < fin_idx && fin_idx < events.len() - 1,
        "ToolCall < FinishReason < Done order"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_streams_first_token_before_upstream_finishes() {
    let first = format!("data: {}\n\n", ok_chunk(json!({"content": "PART_A"}), None));
    let second = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        ok_chunk(json!({"content": "PART_B"}), Some("stop"))
    );
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let rx_slot = std::sync::Arc::new(std::sync::Mutex::new(Some(rx)));
    let srv = LoopbackServer::start(move |_| {
        let gate = match rx_slot.lock() {
            Ok(mut g) => g.take(),
            Err(e) => e.into_inner().take(),
        };
        TestReply::sse_two_phase(&first, &second, gate)
    });
    let eng = make_engine(&srv.url("/v1"));
    let mut stream = eng.stream_chat(req("label"));

    let got_first = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .unwrap_or_else(|_| {
            panic!("first token timed out before upstream finished (stream buffered)")
        })
        .unwrap_or_else(|| panic!("stream ended before first token"));
    match got_first {
        Ok(EngineEvent::Token { delta }) => assert_eq!(delta, "PART_A"),
        other => panic!("expected Token PART_A first, got {other:?}"),
    }

    tx.send(()).unwrap_or_else(|e| panic!("release gate: {e}"));
    let rest = tokio::time::timeout(Duration::from_secs(5), async {
        let mut v = Vec::new();
        while let Some(ev) = stream.next().await {
            v.push(ev);
        }
        v
    })
    .await
    .unwrap_or_else(|_| panic!("rest of stream timed out"));
    assert!(
        rest.iter()
            .any(|e| matches!(e, Ok(EngineEvent::Token { delta }) if delta == "PART_B")),
        "got PART_B after release: {rest:?}"
    );
    assert!(
        matches!(rest.last(), Some(Ok(EngineEvent::Done))),
        "Done last: {rest:?}"
    );
    drop(stream);
    drop(srv);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_401_error_redacts_key_and_stops() {
    let body = format!("{{\"error\":\"token {KEY} rejected\"}}");
    let srv = LoopbackServer::start(move |_| TestReply::json(401, &body));
    let eng = make_engine(&srv.url("/v1"));
    let events = collect_all(&eng, req("label")).await;
    assert_eq!(
        events.len(),
        1,
        "single Err item then stream end: {events:?}"
    );
    match &events[0] {
        Err(e) => {
            let s = e.to_string();
            assert!(
                !s.contains(KEY) && !format!("{e:?}").contains(KEY),
                "API key leaked in error: {s}"
            );
            assert!(
                s.contains("401") || s.contains("****"),
                "401 status preserved in redacted error: {s}"
            );
        }
        other => panic!("expected Err for 401, got {other:?}"),
    }
    assert!(
        !events.iter().any(|e| matches!(e, Ok(EngineEvent::Done))),
        "no Done on 401"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_midstream_error_frame_redacted_no_done_no_after() {
    let stream = sse_text(&[
        ok_chunk(json!({"content": "before"}), None),
        json!({"error": {"message": format!("upstream rejected key {KEY}")}}),
        ok_chunk(json!({"content": "after"}), Some("stop")),
    ]);
    let srv = LoopbackServer::start(move |_| TestReply::text(200, "text/event-stream", &stream));
    let eng = make_engine(&srv.url("/v1"));
    let events = collect_all(&eng, req("label")).await;
    let tokens: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            Ok(EngineEvent::Token { delta }) => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        tokens.contains(&"before"),
        "token before error delivered: {events:?}"
    );
    assert!(
        !tokens.contains(&"after"),
        "no tokens after error frame: {events:?}"
    );
    let errs: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Err(err) => Some(err.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(errs.len(), 1, "exactly one error yielded: {events:?}");
    assert!(
        !errs[0].contains(KEY),
        "mid-stream error leaked key: {}",
        errs[0]
    );
    assert!(
        !events.iter().any(|e| matches!(e, Ok(EngineEvent::Done))),
        "no Done after mid-stream error"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_cross_origin_302_refused_server_b_zero() {
    let b =
        LoopbackServer::start(|_| TestReply::text(200, "text/event-stream", "data: [DONE]\n\n"));
    let b_url = b.base_url.clone();
    let a = LoopbackServer::start(move |_| {
        TestReply::redirect(302, &format!("{b_url}/chat/completions"))
    });
    let eng = make_engine(&a.url("/v1"));
    let events = collect_all(&eng, req("label")).await;
    assert_eq!(
        b.count(),
        0,
        "cross-origin redirect target server B must receive 0 requests"
    );
    assert_eq!(events.len(), 1, "single refusal error: {events:?}");
    match &events[0] {
        Err(e) => {
            let msg = e.to_string().to_lowercase();
            assert!(
                msg.contains("redirect"),
                "redirect refusal explains redirect: {msg}"
            );
            assert!(
                !e.to_string().contains(KEY),
                "key not leaked on redirect error"
            );
        }
        other => panic!("expected Err on 302, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_empty_200_yields_error_without_done() {
    let srv = LoopbackServer::start(|_| TestReply::text(200, "text/event-stream", ""));
    let eng = make_engine(&srv.url("/v1"));
    let events = collect_all(&eng, req("label")).await;
    let errs: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Err(err) => Some(err.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(errs.len(), 1, "one error on empty 200 stream: {events:?}");
    assert!(
        errs[0].to_lowercase().contains("empty"),
        "error names empty stream: {}",
        errs[0]
    );
    assert!(
        !events.iter().any(|e| matches!(e, Ok(EngineEvent::Done))),
        "no Done on empty stream"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_non_object_tool_args_emit_unread_without_toolcall() {
    let stream = sse_text(&[
        ok_chunk(
            json!({"tool_calls": [{"index": 0, "id": "bad1", "function": {"name": "read", "arguments": "not-json"}}]}),
            None,
        ),
        ok_chunk(json!({}), Some("tool_calls")),
    ]);
    let srv = LoopbackServer::start(move |_| TestReply::text(200, "text/event-stream", &stream));
    let eng = make_engine(&srv.url("/v1"));
    let events = collect_all(&eng, req("label")).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Ok(EngineEvent::UnreadToolCall))),
        "UnreadToolCall emitted: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Ok(EngineEvent::ToolCall { .. }))),
        "malformed args never emitted as ToolCall: {events:?}"
    );
}

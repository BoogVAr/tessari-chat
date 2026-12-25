//! Loopback SSE tests for CloudAnthropicEngine transport and stream translation.

use std::collections::BTreeMap;
use std::time::Duration;

use futures::StreamExt;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_core::Result as CoreResult;
use tessari_chat_types::{ChatId, EngineId, MessageId};

use super::cloud_anthropic::CloudAnthropicEngine;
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

fn make_engine(base: &str) -> CloudAnthropicEngine {
    CloudAnthropicEngine::new(
        EngineId::new("cloud-a"),
        base.to_string(),
        "claude-bound".to_string(),
        KEY.to_string(),
        BTreeMap::new(),
        &[],
    )
    .unwrap_or_else(|e| panic!("engine new: {e}"))
    .with_context_window(4096)
}

fn req(label: &str) -> ChatRequest {
    ChatRequest::new(
        ChatId::new(),
        EngineId::new("cloud-a"),
        vec![msg(Role::System, "be brief"), msg(Role::User, "hello")],
        label,
    )
    .unwrap_or_else(|e| panic!("req: {e}"))
}

async fn collect_all(
    engine: &CloudAnthropicEngine,
    r: ChatRequest,
) -> Vec<CoreResult<EngineEvent>> {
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

fn anth_frame(ty: &str, json_body: &str) -> String {
    format!("event: {ty}\ndata: {json_body}\n\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anth_loopback_messages_url_headers_model_and_sse_translation() {
    let body = format!(
        "{}{}{}{}{}{}",
        anth_frame(
            "message_start",
            r#"{"type":"message_start","message":{"usage":{"input_tokens":12,"output_tokens":1}}}"#
        ),
        anth_frame(
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#
        ),
        anth_frame(
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Anth"}}"#
        ),
        anth_frame(
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ropic"}}"#
        ),
        anth_frame(
            "message_delta",
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":34}}"#
        ),
        anth_frame("message_stop", r#"{"type":"message_stop"}"#),
    );
    let srv = LoopbackServer::start(move |_| TestReply::text(200, "text/event-stream", &body));
    let eng = make_engine(&srv.url("/v1"));
    let events = collect_all(&eng, req("Label / wrong-model")).await;

    assert_eq!(srv.count(), 1, "one POST reached loopback");
    let req0 = &srv.snapshot()[0];
    assert_eq!(req0.method, "POST");
    assert_eq!(req0.path, "/v1/messages");
    assert_eq!(req0.header("x-api-key"), Some("test-key-0001"));
    assert_eq!(req0.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(
        req0.header("authorization"),
        None,
        "no Bearer on Anthropic chat"
    );
    let raw = String::from_utf8_lossy(&req0.body);
    assert!(
        raw.contains(r#""model":"claude-bound""#) || raw.contains(r#""model": "claude-bound""#),
        "bound model on wire: {raw}"
    );

    let text: String = events
        .iter()
        .filter_map(|e| match e {
            Ok(EngineEvent::Token { delta }) => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Anthropic", "text deltas streamed: {events:?}");
    assert!(
        events.iter().any(|e| matches!(
            e,
            Ok(EngineEvent::Usage {
                prompt_tokens: 12,
                completion_tokens: 34,
                ..
            })
        )),
        "usage exact 12/34: {events:?}"
    );
    assert!(
        matches!(events.last(), Some(Ok(EngineEvent::Done))),
        "Done last: {events:?}"
    );
    let fin = events
        .iter()
        .position(|e| matches!(e, Ok(EngineEvent::FinishReason { reason }) if reason == "stop"))
        .unwrap_or_else(|| panic!("FinishReason stop missing"));
    assert!(fin < events.len() - 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anth_loopback_two_phase_incremental_liveness() {
    let first = format!(
        "{}{}",
        anth_frame(
            "message_start",
            r#"{"type":"message_start","message":{"usage":{"input_tokens":3,"output_tokens":1}}}"#
        ),
        anth_frame(
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"FIRST_"}}"#
        ),
    );
    let second = format!(
        "{}{}{}{}",
        anth_frame(
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"SECOND"}}"#
        ),
        anth_frame(
            "content_block_stop",
            r#"{"type":"content_block_stop","index":0}"#
        ),
        anth_frame(
            "message_delta",
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}"#
        ),
        anth_frame("message_stop", r#"{"type":"message_stop"}"#),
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
    let first_ev = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .unwrap_or_else(|_| panic!("first token timed out before upstream finished"))
        .unwrap_or_else(|| panic!("stream ended early"));
    assert!(
        matches!(&first_ev, Ok(EngineEvent::Token { delta }) if delta == "FIRST_"),
        "got first token before gate release: {first_ev:?}"
    );
    tx.send(()).unwrap_or_else(|e| panic!("release: {e}"));
    let rest = tokio::time::timeout(Duration::from_secs(5), async {
        let mut v = Vec::new();
        while let Some(ev) = stream.next().await {
            v.push(ev);
        }
        v
    })
    .await
    .unwrap_or_else(|_| panic!("rest timed out"));
    assert!(
        rest.iter()
            .any(|e| matches!(e, Ok(EngineEvent::Token { delta }) if delta == "SECOND")),
        "second token arrived: {rest:?}"
    );
    assert!(
        matches!(rest.last(), Some(Ok(EngineEvent::Done))),
        "Done last: {rest:?}"
    );
    drop(stream);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anth_loopback_401_redacts_key_and_no_done() {
    let b = format!("{{\"error\":\"bad key {KEY}\"}}");
    let srv = LoopbackServer::start(move |_| TestReply::json(401, &b));
    let eng = make_engine(&srv.url("/v1"));
    let events = collect_all(&eng, req("label")).await;
    assert_eq!(events.len(), 1, "one Err then end: {events:?}");
    match &events[0] {
        Err(e) => {
            assert!(
                !e.to_string().contains(KEY) && !format!("{e:?}").contains(KEY),
                "key leaked: {e}"
            );
            assert!(
                e.to_string().contains("401") || e.to_string().contains("****"),
                "401 preserved: {e}"
            );
        }
        other => panic!("expected Err on 401, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anth_loopback_cross_origin_302_server_b_zero() {
    let b = LoopbackServer::start(|_| TestReply::text(200, "text/event-stream", ""));
    let b_url = b.base_url.clone();
    let a =
        LoopbackServer::start(move |_| TestReply::redirect(302, &format!("{b_url}/v1/messages")));
    let eng = make_engine(&a.url("/v1"));
    let events = collect_all(&eng, req("label")).await;
    assert_eq!(b.count(), 0, "server B got 0 requests on cross-origin 302");
    assert_eq!(events.len(), 1);
    match &events[0] {
        Err(e) => assert!(
            e.to_string().to_lowercase().contains("redirect"),
            "redirect refusal: {e}"
        ),
        other => panic!("expected redirect Err, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anth_loopback_empty_200_yields_error_no_done() {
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
    assert_eq!(errs.len(), 1, "one Err on empty stream: {events:?}");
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

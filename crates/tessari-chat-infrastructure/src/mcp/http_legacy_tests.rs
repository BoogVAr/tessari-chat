//! Streamable HTTP session and security tests (http_legacy_tests).

use super::http::HttpClient;
use super::http_fixture::{json_reply_h, rpc_ok, FixtureReply, HttpFixture, RecordedRequest};
use super::http_legacy_test_common::{fast_http, init_body, session_router, spec};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_session_header_echoed_and_http_404_triggers_single_reinitialize() {
    let fx = HttpFixture::start(session_router());
    let client = HttpClient::connect(spec(&fx.url, "legacy"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("legacy connect failed: {e}"));
    let tools = client
        .list_tools()
        .await
        .unwrap_or_else(|e| panic!("list_tools after re-init failed: {e}"));
    assert_eq!(tools.len(), 1);

    let reqs = fx.requests();
    let inits: Vec<&RecordedRequest> = reqs
        .iter()
        .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize"))
        .collect();
    assert_eq!(
        inits.len(),
        2,
        "exactly 1 initial initialize + 1 re-initialize"
    );
    assert!(!inits[0].headers.contains_key("mcp-session-id"));
    assert!(
        !inits[1].headers.contains_key("mcp-session-id"),
        "re-initialize sends NO session header"
    );

    let inited: Vec<&RecordedRequest> = reqs
        .iter()
        .filter(|r| {
            r.body.get("method").and_then(Value::as_str) == Some("notifications/initialized")
        })
        .collect();
    assert_eq!(
        inited.len(),
        2,
        "notifications/initialized after each initialize"
    );
    assert_eq!(
        inited[0].headers.get("mcp-session-id").map(String::as_str),
        Some("sess-1")
    );
    assert_eq!(
        inited[1].headers.get("mcp-session-id").map(String::as_str),
        Some("sess-2")
    );
    for n in &inited {
        assert_eq!(
            n.headers.get("mcp-protocol-version").map(String::as_str),
            Some("2025-11-25")
        );
    }

    let lists: Vec<&RecordedRequest> = reqs
        .iter()
        .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/list"))
        .collect();
    assert_eq!(lists.len(), 2, "original tools/list retried ONCE after 404");
    assert_eq!(
        lists[0].headers.get("mcp-session-id").map(String::as_str),
        Some("sess-1")
    );
    assert_eq!(
        lists[1].headers.get("mcp-session-id").map(String::as_str),
        Some("sess-2")
    );

    // close() sends DELETE with current session and tolerates HTTP 405
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close must tolerate 405 DELETE response: {e}"));
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("second close idempotent: {e}"));
    let all_after_close = fx.requests();
    let deletes: Vec<&RecordedRequest> = all_after_close
        .iter()
        .filter(|r| r.method == "DELETE")
        .collect();
    assert_eq!(
        deletes.len(),
        1,
        "close sends exactly one DELETE even when called twice"
    );
    assert_eq!(
        deletes[0].headers.get("mcp-session-id").map(String::as_str),
        Some("sess-2")
    );
    assert_eq!(deletes[0].headers.get("authorization"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_second_404_after_reinit_fails_without_reinitialize_loop() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "initialize" => {
                static N: AtomicU64 = AtomicU64::new(0);
                let n = N.fetch_add(1, Ordering::SeqCst) + 1;
                json_reply_h(
                    200,
                    vec![("MCP-Session-Id", &format!("s-{n}"))],
                    &init_body(id, "2025-11-25"),
                )
            }
            "notifications/initialized" => FixtureReply::Raw {
                status: 202,
                headers: vec![],
                body: Vec::new(),
            },
            "tools/list" => FixtureReply::Raw {
                status: 404,
                headers: vec![],
                body: Vec::new(),
            },
            _ => FixtureReply::Raw {
                status: 202,
                headers: vec![],
                body: Vec::new(),
            },
        }
    });
    let client = HttpClient::connect(spec(&fx.url, "legacy"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    let res = client.list_tools().await;
    assert!(
        res.is_err(),
        "tools/list must fail when session still 404 after single re-init"
    );
    assert_eq!(
        fx.requests()
            .iter()
            .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize"))
            .count(),
        2,
        "at most 2 initialize total (initial + 1 re-init), never unbounded loop"
    );
    assert_eq!(
        fx.requests()
            .iter()
            .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/list"))
            .count(),
        2
    );
    client.close().await.ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_concurrent_404s_share_one_single_flight_reinitialize() {
    let expired = Arc::new(AtomicBool::new(false));
    let exp_c = Arc::clone(&expired);
    let fx = HttpFixture::start(move |r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "initialize" => {
                static N: AtomicU64 = AtomicU64::new(0);
                let n = N.fetch_add(1, Ordering::SeqCst) + 1;
                json_reply_h(
                    200,
                    vec![("MCP-Session-Id", &format!("s-{n}"))],
                    &init_body(id, "2025-11-25"),
                )
            }
            "notifications/initialized" => FixtureReply::Raw {
                status: 202,
                headers: vec![],
                body: Vec::new(),
            },
            "tools/call" => {
                let sess = r
                    .headers
                    .get("mcp-session-id")
                    .map(String::as_str)
                    .unwrap_or("");
                if exp_c.load(Ordering::SeqCst) && sess == "s-1" {
                    return FixtureReply::Raw {
                        status: 404,
                        headers: vec![],
                        body: b"expired".to_vec(),
                    };
                }
                rpc_ok(
                    id,
                    json!({"content": [{"type": "text", "text": format!("ok-{sess}")}]}),
                )
            }
            _ => FixtureReply::Raw {
                status: 202,
                headers: vec![],
                body: Vec::new(),
            },
        }
    });
    let client = Arc::new(
        HttpClient::connect(spec(&fx.url, "legacy"), fast_http())
            .await
            .unwrap_or_else(|e| panic!("connect failed: {e}")),
    );
    expired.store(true, Ordering::SeqCst);

    let mut handles = Vec::new();
    for _ in 0..4 {
        let c = Arc::clone(&client);
        handles.push(tokio::spawn(async move {
            c.call_tool("echo", json!({}), None, watch::channel(false).1)
                .await
        }));
    }
    for h in handles {
        let out = tokio::time::timeout(Duration::from_secs(4), h)
            .await
            .unwrap_or_else(|_| panic!("concurrent call hung after session expiry"))
            .unwrap_or_else(|e| panic!("join failed: {e}"))
            .unwrap_or_else(|e| panic!("concurrent call failed after re-init: {e}"));
        assert_eq!(out.text, "ok-s-2");
    }
    assert_eq!(
        fx.requests()
            .iter()
            .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize"))
            .count(),
        2,
        "4 concurrent 404 responses trigger exactly ONE single-flight re-initialize"
    );
    client.close().await.ok();
}

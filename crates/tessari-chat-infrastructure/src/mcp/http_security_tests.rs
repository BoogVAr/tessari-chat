//! Streamable HTTP session and security tests (http_security_tests).

use super::error::McpError;
use super::http::HttpClient;
use super::http_fixture::{
    json_reply, rpc_err, rpc_ok, FixtureReply, HttpFixture, RecordedRequest,
};
use super::http_legacy_test_common::{echo_tools, fast_http, spec};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::watch;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_custom_headers_auth_401_and_error_message_secret_redaction() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        let ok_auth = r.headers.get("authorization").map(String::as_str)
            == Some("Bearer static-secret-token-1234567890")
            && r.headers.get("x-custom").map(String::as_str) == Some("custom-static-value");
        if !ok_auth {
            return FixtureReply::Raw {
                status: 401,
                headers: vec![("WWW-Authenticate".to_string(), "Bearer realm=\"mcp\", resource_metadata=\"https://auth.example.com/.well-known/oauth-protected-resource\"".to_string())],
                body: b"unauthorized".to_vec(),
            };
        }
        match method {
            "server/discover" => rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]})),
            "tools/list" => rpc_ok(id, echo_tools()),
            _ => rpc_err(id, -32601, "no", None),
        }
    });
    // Wrong token -> typed AuthRequired with resource_metadata and no token leak
    let mut bad = spec(&fx.url, "auto");
    bad.headers.insert(
        "Authorization".to_string(),
        "Bearer wrong-token-value-999999".to_string(),
    );
    bad.headers
        .insert("X-Custom".to_string(), "custom-static-value".to_string());
    let err = match HttpClient::connect(bad, fast_http()).await {
        Err(e) => e,
        Ok(c) => {
            c.close().await.ok();
            panic!("expected AuthRequired");
        }
    };
    match &err {
        McpError::AuthRequired {
            status,
            resource_metadata,
        } => {
            assert_eq!(*status, 401);
            assert_eq!(
                resource_metadata.as_deref(),
                Some("https://auth.example.com/.well-known/oauth-protected-resource")
            );
        }
        other => panic!("expected AuthRequired, got {other:?}"),
    }
    assert!(
        !err.to_string().contains("wrong-token-value-999999")
            && !format!("{err:?}").contains("wrong-token-value-999999")
    );

    // Correct static headers -> authenticated connect + list_tools succeed
    let mut good = spec(&fx.url, "auto");
    good.headers.insert(
        "Authorization".to_string(),
        "Bearer static-secret-token-1234567890".to_string(),
    );
    good.headers
        .insert("X-Custom".to_string(), "custom-static-value".to_string());
    good.secrets
        .push("static-secret-token-1234567890".to_string());
    let good_dbg = format!("{good:?}");
    assert!(
        !good_dbg.contains("static-secret-token-1234567890"),
        "HttpConnectSpec Debug never leaks header values"
    );
    let client = HttpClient::connect(good, fast_http())
        .await
        .unwrap_or_else(|e| panic!("good auth connect failed: {e}"));
    assert_eq!(client.list_tools().await.map(|v| v.len()), Ok(1));
    client.close().await.ok();

    // Server echoes Authorization token in JSON-RPC error message -> client redacts it in Display and Debug
    let fx_echo = HttpFixture::start(|_: &RecordedRequest| {
        json_reply(
            200,
            &json!({"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"upstream rejected Bearer static-secret-token-1234567890"}}),
        )
    });
    let mut es = spec(&fx_echo.url, "auto");
    es.headers.insert(
        "Authorization".to_string(),
        "Bearer static-secret-token-1234567890".to_string(),
    );
    es.secrets
        .push("static-secret-token-1234567890".to_string());
    let echo_err = match HttpClient::connect(es, fast_http()).await {
        Err(e) => e,
        Ok(c) => {
            c.close().await.ok();
            panic!("expected error from server echoing error");
        }
    };
    assert!(
        !echo_err
            .to_string()
            .contains("static-secret-token-1234567890"),
        "Display leaked secret: {echo_err}"
    );
    assert!(
        !format!("{echo_err:?}").contains("static-secret-token-1234567890"),
        "Debug leaked secret: {echo_err:?}"
    );
    assert!(
        echo_err.to_string().contains("[redacted]"),
        "redaction marker present: {echo_err}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_cross_origin_redirect_never_followed_or_leaks_auth_header() {
    let target = HttpFixture::start(|_: &RecordedRequest| {
        rpc_ok(1, json!({"supportedVersions": ["2026-07-28"]}))
    });
    let target_url = target.url.clone();
    let origin = HttpFixture::start(move |_: &RecordedRequest| FixtureReply::Raw {
        status: 307,
        headers: vec![("Location".to_string(), target_url.clone())],
        body: Vec::new(),
    });
    let mut s = spec(&origin.url, "auto");
    s.headers.insert(
        "Authorization".to_string(),
        "Bearer redirect-secret-auth-777777".to_string(),
    );
    let res = HttpClient::connect(s, fast_http()).await;
    assert!(
        res.is_err(),
        "cross-origin 307 redirect must be refused as typed error, never followed"
    );
    assert!(matches!(res.err(), Some(McpError::Transport { .. })));
    assert_eq!(
        origin.requests().len(),
        1,
        "origin receives exactly the initial probe, no redirect chain"
    );
    assert_eq!(
        target.requests().len(),
        0,
        "cross-origin redirect target receives ZERO requests (Authorization never leaks)"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_call_cancel_drops_sse_stream_and_server_observes_disconnect() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "server/discover" => rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]})),
            "tools/call" => {
                let name = r
                    .body
                    .get("params")
                    .and_then(|p| p.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if name == "hang_tool" {
                    FixtureReply::SseEvents {
                        events: vec![": stream-opened\n\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"progress\":0}}\n\n".to_string()],
                        keep_open: true,
                    }
                } else {
                    rpc_ok(
                        id,
                        json!({"content": [{"type": "text", "text": "after-cancel-ok"}]}),
                    )
                }
            }
            _ => rpc_err(id, -32601, "no", None),
        }
    });
    let client = HttpClient::connect(spec(&fx.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let c2 = client.clone();
    let handle = tokio::spawn(async move {
        c2.call_tool(
            "hang_tool",
            json!({}),
            Some(Duration::from_secs(10)),
            cancel_rx,
        )
        .await
    });
    fx.wait_requests(|rs| {
        rs.iter()
            .any(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/call"))
    })
    .await;
    cancel_tx
        .send(true)
        .unwrap_or_else(|_| panic!("cancel send failed"));
    let res = tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .unwrap_or_else(|_| panic!("hanging SSE call did not finish within 2s of cancel"))
        .unwrap_or_else(|e| panic!("join failed: {e}"));
    assert_eq!(
        res.err(),
        Some(McpError::Cancelled),
        "cancelled modern HTTP SSE call returns Cancelled"
    );
    fx.wait_disconnects(1).await;

    // Client still usable for subsequent calls after per-request SSE stream closed on cancel
    let after = client
        .call_tool("echo", json!({}), None, watch::channel(false).1)
        .await
        .unwrap_or_else(|e| panic!("call after cancel failed: {e}"));
    assert_eq!(after.text, "after-cancel-ok");
    client.close().await.ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_call_timeout_budget_and_url_protocol_validation() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "server/discover" => rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]})),
            "tools/call" => FixtureReply::SseEvents {
                events: vec![": no-response-yet\n\n".to_string()],
                keep_open: true,
            },
            _ => rpc_err(id, -32601, "no", None),
        }
    });
    let client = HttpClient::connect(spec(&fx.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    let r = client
        .call_tool(
            "slow_tool",
            json!({}),
            Some(Duration::from_millis(120)),
            watch::channel(false).1,
        )
        .await;
    assert!(
        matches!(r, Err(McpError::Timeout { .. })),
        "slow SSE call times out at budget, got {r:?}"
    );
    fx.wait_disconnects(1).await;
    client.close().await.ok();

    for bad_url in [
        "ftp://example.com/mcp",
        "file:///tmp/mcp",
        "http://user:pass@127.0.0.1:12345/mcp",
        "not-a-url",
    ] {
        let s = spec(bad_url, "auto");
        let err = match HttpClient::connect(s, fast_http()).await {
            Err(e) => e,
            Ok(c) => {
                c.close().await.ok();
                panic!("expected URL validation error for {bad_url}");
            }
        };
        assert!(
            matches!(err, McpError::InvalidParameter { .. }),
            "expected InvalidParameter for bad url, got {err}"
        );
    }
    let s_sse = spec("http://127.0.0.1:9/mcp", "sse");
    assert!(
        matches!(
            HttpClient::connect(s_sse, fast_http()).await.err(),
            Some(McpError::InvalidParameter { .. })
        ),
        "deprecated HTTP+SSE transport protocol selector refused"
    );
}

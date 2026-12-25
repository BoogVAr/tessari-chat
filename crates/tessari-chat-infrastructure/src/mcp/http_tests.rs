//! Streamable HTTP tests (http_tests).

use super::http::HttpClient;
use super::http_fixture::{rpc_err, rpc_ok, FixtureReply, HttpFixture, RecordedRequest};
use super::http_test_common::{fast_http, spec, weather_or_echo_sse};
use serde_json::{json, Value};
use tokio::sync::watch;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modern_http_sends_protocol_version_and_mcp_method_headers_matching_meta() {
    let fx = HttpFixture::start(weather_or_echo_sse);
    let client = HttpClient::connect(spec(&fx.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("modern http connect failed: {e}"));
    assert!(client.is_modern() && client.protocol_version() == "2026-07-28");
    assert_eq!(
        client
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("list failed: {e}"))
            .len(),
        2
    );
    let out = client
        .call_tool("weather", json!({}), None, watch::channel(false).1)
        .await
        .unwrap_or_else(|e| panic!("weather call failed: {e}"));
    assert_eq!(
        out.text, "sunny-json",
        "application/json direct response parsed"
    );

    let reqs = fx.requests();
    assert!(
        reqs.iter().all(|r| r.method == "POST" && r.path == "/mcp"),
        "modern Streamable HTTP uses POST only"
    );
    assert!(
        !reqs
            .iter()
            .any(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize")),
        "modern auto flow on succeeding modern server never sends initialize"
    );
    for r in &reqs {
        let accept = r.headers.get("accept").cloned().unwrap_or_default();
        assert!(
            accept.contains("application/json") && accept.contains("text/event-stream"),
            "Accept: {accept}"
        );
        assert_eq!(
            r.headers.get("content-type").map(String::as_str),
            Some("application/json")
        );
        let hdr_pv = r
            .headers
            .get("mcp-protocol-version")
            .cloned()
            .unwrap_or_default();
        assert_eq!(hdr_pv, "2026-07-28");
        assert_eq!(
            r.headers.get("mcp-method").cloned(),
            r.body
                .get("method")
                .and_then(Value::as_str)
                .map(str::to_string)
        );
        let meta = r.body.get("params").and_then(|p| p.get("_meta"));
        assert_eq!(
            meta.and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"))
                .and_then(Value::as_str),
            Some(hdr_pv.as_str())
        );
        assert!(meta
            .and_then(|m| m.get("io.modelcontextprotocol/clientCapabilities"))
            .is_some());
        assert!(
            !r.headers.contains_key("mcp-session-id"),
            "modern never echoes Mcp-Session-Id"
        );
        assert!(
            !r.headers.contains_key("last-event-id"),
            "modern never sends Last-Event-ID"
        );
    }
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modern_http_sets_mcp_method_header_for_all_requests() {
    let fx = HttpFixture::start(weather_or_echo_sse);
    for proto in ["auto", "2026-07-28"] {
        let client = HttpClient::connect(spec(&fx.url, proto), fast_http())
            .await
            .unwrap_or_else(|e| panic!("connect failed ({proto}): {e}"));
        client
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("list failed: {e}"));
        client
            .call_tool("echo", json!({}), None, watch::channel(false).1)
            .await
            .unwrap_or_else(|e| panic!("call failed: {e}"));
        client
            .close()
            .await
            .unwrap_or_else(|e| panic!("close failed: {e}"));
    }
    let reqs = fx.requests();
    assert!(reqs.len() >= 6);
    for r in &reqs {
        assert_eq!(
            r.headers.get("mcp-method").map(String::as_str),
            r.body.get("method").and_then(Value::as_str)
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modern_tools_call_sets_mcp_name_header_and_sanitizes_non_ascii() {
    let fx = HttpFixture::start(weather_or_echo_sse);
    let client = HttpClient::connect(spec(&fx.url, "2026-07-28"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    client
        .call_tool("weather", json!({}), None, watch::channel(false).1)
        .await
        .unwrap_or_else(|e| panic!("weather failed: {e}"));
    let cyrillic = "\u{043f}\u{043e}\u{0433}\u{043e}\u{0434}\u{0430}";
    let out = client
        .call_tool(cyrillic, json!({}), None, watch::channel(false).1)
        .await
        .unwrap_or_else(|e| panic!("cyrillic tool failed: {e}"));
    assert_eq!(out.text, "sse-multi-ok");

    let reqs = fx.requests();
    let calls: Vec<&RecordedRequest> = reqs
        .iter()
        .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/call"))
        .collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0].headers.get("mcp-name").map(String::as_str),
        Some("weather")
    );
    assert_eq!(
        calls[1].headers.get("mcp-name").map(String::as_str),
        Some("=?base64?0L/QvtCz0L7QtNCw?=")
    );
    assert_eq!(
        calls[1]
            .body
            .get("params")
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str),
        Some(cyrillic)
    );
    for c in &calls {
        assert!(c
            .headers
            .get("mcp-name")
            .map(|v| v.is_ascii())
            .unwrap_or(false));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modern_http_never_sends_last_event_id_header() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "server/discover" => rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]})),
            "tools/list" => FixtureReply::SseEvents {
                events: vec![format!("id: sse-event-42\ndata: {{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"tools\":[{{\"name\":\"t1\",\"inputSchema\":{{\"type\":\"object\"}}}}]}}}}\n\n")],
                keep_open: false,
            },
            "tools/call" => rpc_ok(id, json!({"content":[{"type":"text","text":"ok"}]})),
            _ => rpc_err(id, -32601, "no", None),
        }
    });
    let client = HttpClient::connect(spec(&fx.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    assert_eq!(
        client
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("list failed: {e}"))
            .len(),
        1
    );
    client
        .call_tool("t1", json!({}), None, watch::channel(false).1)
        .await
        .unwrap_or_else(|e| panic!("call failed: {e}"));
    assert!(fx
        .requests()
        .iter()
        .all(|r| !r.headers.contains_key("last-event-id")));
    client
        .close()
        .await
        .unwrap_or_else(|e| panic!("close failed: {e}"));
}

//! Streamable HTTP tests (http_modern_more_tests).

use super::error::McpError;
use super::http::HttpClient;
use super::http_fixture::{
    json_reply_h, rpc_err, rpc_ok, FixtureReply, HttpFixture, RecordedRequest,
};
use super::http_test_common::{fast_http, modern_tools, spec};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::watch;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_list_tools_x_mcp_param_mirror_excludes_invalid_tools_and_shapes_errors() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "server/discover" => rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]})),
            "tools/list" => rpc_ok(
                id,
                json!({"tools": [
                    {"name": "sql_tool", "inputSchema": {"type": "object", "properties": {"region": {"type": "string", "x-mcp-header": "region"}}}},
                    {"name": "bad_number", "inputSchema": {"type": "object", "properties": {"p": {"type": "number", "x-mcp-header": "p"}}}},
                    {"name": "bad_root", "inputSchema": {"type": "object", "x-mcp-header": "root", "properties": {}}}
                ]}),
            ),
            "tools/call" => {
                let name = r
                    .body
                    .get("params")
                    .and_then(|p| p.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if name == "bad_tool_result" {
                    rpc_ok(
                        id,
                        json!({"content": [{"type": "text", "text": "bad detail"}], "isError": true}),
                    )
                } else if name == "mrtr_tool" {
                    rpc_ok(
                        id,
                        json!({"resultType": "input_required", "inputRequests": {"a": {}}}),
                    )
                } else {
                    rpc_ok(id, json!({"content": [{"type": "text", "text": "sql-ok"}]}))
                }
            }
            _ => rpc_err(id, -32601, "no", None),
        }
    });
    let client = HttpClient::connect(spec(&fx.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    let tools = client
        .list_tools()
        .await
        .unwrap_or_else(|e| panic!("list failed: {e}"));
    assert_eq!(
        tools.len(),
        1,
        "invalid x-mcp-header tools excluded from HTTP tools/list"
    );
    assert_eq!(tools[0].name, "sql_tool");

    client
        .call_tool(
            "sql_tool",
            json!({"region": "eu-west"}),
            None,
            watch::channel(false).1,
        )
        .await
        .unwrap_or_else(|e| panic!("sql call failed: {e}"));
    client
        .call_tool(
            "sql_tool",
            json!({"region": Value::Null}),
            None,
            watch::channel(false).1,
        )
        .await
        .unwrap_or_else(|e| panic!("null call failed: {e}"));
    let err_out = client
        .call_tool("bad_tool_result", json!({}), None, watch::channel(false).1)
        .await
        .unwrap_or_else(|e| panic!("tool isError outcome: {e}"));
    assert!(err_out.is_error && err_out.text == "bad detail");
    assert_eq!(
        client
            .call_tool("mrtr_tool", json!({}), None, watch::channel(false).1)
            .await
            .err(),
        Some(McpError::UnsupportedInteraction)
    );

    let reqs = fx.requests();
    let calls: Vec<&RecordedRequest> = reqs
        .iter()
        .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/call"))
        .collect();
    assert_eq!(
        calls[0].headers.get("mcp-param-region").map(String::as_str),
        Some("eu-west")
    );
    assert!(!calls[1].headers.contains_key("mcp-param-region"));
    client.close().await.ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modern_http_negotiates_32022_mutual_version_and_never_falls_back_on_modern_error() {
    let attempts = Arc::new(AtomicU64::new(0));
    let at_c = Arc::clone(&attempts);
    let fx_a = HttpFixture::start(move |r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        if method == "server/discover" {
            let n = at_c.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                return json_reply_h(
                    400,
                    vec![],
                    &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32022,"message":"Unsupported","data":{"supported":["2026-07-28","2099-01-01"]}}}),
                );
            }
            return rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]}));
        }
        if method == "tools/list" {
            return rpc_ok(id, json!({"tools": modern_tools()}));
        }
        rpc_err(id, -32601, "no", None)
    });
    let client_a = HttpClient::connect(spec(&fx_a.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("32022 mutual retry connect failed: {e}"));
    assert!(client_a.is_modern());
    assert_eq!(
        client_a
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("list failed: {e}"))
            .len(),
        2
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert!(!fx_a
        .requests()
        .iter()
        .any(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize")));
    client_a.close().await.ok();

    let fx_b = HttpFixture::start(|r: &RecordedRequest| {
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        json_reply_h(
            400,
            vec![],
            &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32022,"message":"Unsupported","data":{"supported":["2025-11-25"]}}}),
        )
    });
    let err_b = match HttpClient::connect(spec(&fx_b.url, "auto"), fast_http()).await {
        Err(e) => e,
        Ok(c) => {
            c.close().await.ok();
            panic!("expected UnsupportedProtocolVersion");
        }
    };
    assert!(
        matches!(err_b, McpError::UnsupportedProtocolVersion { .. }),
        "got {err_b}"
    );
    assert!(!fx_b
        .requests()
        .iter()
        .any(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize")));

    for code in [-32602_i64, -32020] {
        let fx_c = HttpFixture::start(move |r: &RecordedRequest| {
            let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
            json_reply_h(
                400,
                vec![],
                &json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":"modern rejected"}}),
            )
        });
        let err_c = match HttpClient::connect(spec(&fx_c.url, "auto"), fast_http()).await {
            Err(e) => e,
            Ok(c) => {
                c.close().await.ok();
                panic!("expected modern RPC error {code}");
            }
        };
        assert!(
            matches!(err_c, McpError::Rpc { code: got, .. } if got == code),
            "got {err_c:?}"
        );
        assert!(!fx_c
            .requests()
            .iter()
            .any(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize")));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn modern_http_falls_back_to_legacy_on_4xx_non_modern_error_body_and_pinned_modern_does_not()
{
    for (fallback_status, body_text) in [(400_u16, "Bad Request legacy endpoint"), (404_u16, "")] {
        let body_vec = body_text.as_bytes().to_vec();
        let fx = HttpFixture::start(move |r: &RecordedRequest| {
            let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
            let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
            match method {
                "server/discover" => FixtureReply::Raw {
                    status: fallback_status,
                    headers: vec![],
                    body: body_vec.clone(),
                },
                "initialize" => json_reply_h(
                    200,
                    vec![("MCP-Session-Id", "leg-sess-1")],
                    &json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"leg","version":"1"}}}),
                ),
                "notifications/initialized" => FixtureReply::Raw {
                    status: 202,
                    headers: vec![],
                    body: Vec::new(),
                },
                "tools/list" => {
                    assert_eq!(
                        r.headers.get("mcp-session-id").map(String::as_str),
                        Some("leg-sess-1")
                    );
                    assert_eq!(
                        r.headers.get("mcp-protocol-version").map(String::as_str),
                        Some("2025-11-25")
                    );
                    rpc_ok(id, json!({"tools": modern_tools()}))
                }
                _ => FixtureReply::Raw {
                    status: 202,
                    headers: vec![],
                    body: Vec::new(),
                },
            }
        });
        let client = HttpClient::connect(spec(&fx.url, "auto"), fast_http())
            .await
            .unwrap_or_else(|e| panic!("HTTP {fallback_status} fallback failed: {e}"));
        assert!(!client.is_modern() && client.protocol_version() == "2025-11-25");
        assert_eq!(
            client
                .list_tools()
                .await
                .unwrap_or_else(|e| panic!("legacy list failed: {e}"))
                .len(),
            2
        );
        assert_eq!(
            fx.requests()
                .iter()
                .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize"))
                .count(),
            1
        );
        client.close().await.ok();
    }

    let fx_pin = HttpFixture::start(|_: &RecordedRequest| FixtureReply::Raw {
        status: 400,
        headers: vec![],
        body: b"Bad Request".to_vec(),
    });
    assert!(
        HttpClient::connect(spec(&fx_pin.url, "2026-07-28"), fast_http())
            .await
            .is_err()
    );
    assert!(!fx_pin
        .requests()
        .iter()
        .any(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize")));
}

//! Shared helpers for loopback Streamable HTTP test modules.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{json, Value};

use super::http::{HttpConnectSpec, HttpTimeouts};
use super::http_fixture::{json_reply_h, rpc_err, rpc_ok, FixtureReply, RecordedRequest};

pub(super) fn fast_http() -> HttpTimeouts {
    HttpTimeouts {
        request: Duration::from_millis(3_000),
        list: Duration::from_millis(3_000),
        call: Duration::from_secs(3),
    }
}

pub(super) fn spec(url: &str, protocol: &str) -> HttpConnectSpec {
    HttpConnectSpec {
        url: url.to_string(),
        headers: BTreeMap::new(),
        secrets: Vec::new(),
        protocol: protocol.to_string(),
    }
}

pub(super) fn modern_tools() -> Vec<Value> {
    vec![
        json!({"name": "echo", "description": "Echo", "inputSchema": {"type": "object"}}),
        json!({"name": "weather", "description": "Weather", "inputSchema": {"type": "object"}}),
    ]
}

pub(super) fn weather_or_echo_sse(r: &RecordedRequest) -> FixtureReply {
    let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
    let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
    match method {
        "server/discover" => json_reply_h(
            200,
            vec![("MCP-Session-Id", "minted-ignored")],
            &json!({
                "jsonrpc": "2.0", "id": id, "result": {"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}
            }),
        ),
        "tools/list" | "tools/call"
            if r
                .body
                .get("params")
                .and_then(|p| p.get("_meta"))
                .and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"))
                .is_none() =>
        {
            FixtureReply::Raw {
                status: 400,
                headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                body: serde_json::to_vec(
                    &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Missing _meta protocolVersion"}}),
                )
                .unwrap_or_default(),
            }
        }
        "tools/list" => rpc_ok(id, json!({"tools": modern_tools()})),
        "tools/call" => {
            let name = r
                .body
                .get("params")
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if name == "weather" {
                rpc_ok(
                    id,
                    json!({"content": [{"type": "text", "text": "sunny-json"}]}),
                )
            } else {
                let good = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"sse-multi-ok\"}}]}}}}");
                let split_idx = good.find(",\"result\"").unwrap_or(18).saturating_add(1);
                let (part_a, part_b) = good.split_at(split_idx);
                FixtureReply::SseEvents {
                    events: vec![
                        ": keep-alive ping\n\n".to_string(),
                        "data: {\"jsonrpc\":\"2.0\",\"id\":999,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"WRONG-ID\"}]}}\n\n".to_string(),
                        "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{}}\n\n".to_string(),
                        format!("data: {part_a}\ndata: {part_b}\n\n"),
                    ],
                    keep_open: false,
                }
            }
        }
        _ => rpc_err(id, -32601, "unknown", None),
    }
}

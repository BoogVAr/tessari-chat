//! Shared legacy HTTP session fixture builders.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::http::{HttpConnectSpec, HttpTimeouts};
use super::http_fixture::{json_reply_h, rpc_ok, FixtureReply, RecordedRequest};

pub(super) fn fast_http() -> HttpTimeouts {
    HttpTimeouts {
        request: Duration::from_millis(2_000),
        list: Duration::from_secs(2),
        call: Duration::from_secs(2),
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

pub(super) fn echo_tools() -> Value {
    json!({"tools": [{"name": "echo", "description": "Echo", "inputSchema": {"type": "object"}}]})
}

pub(super) fn init_body(id: u64, version: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": {"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": "legacy-fx", "version": "1"}}})
}

pub(super) fn session_router() -> impl Fn(&RecordedRequest) -> FixtureReply + Send + Sync + 'static
{
    let inits = Arc::new(AtomicU64::new(0));
    move |r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "initialize" => {
                let n = inits.fetch_add(1, Ordering::SeqCst) + 1;
                json_reply_h(
                    200,
                    vec![("MCP-Session-Id", &format!("sess-{n}"))],
                    &init_body(id, "2025-11-25"),
                )
            }
            "notifications/initialized" => FixtureReply::Raw {
                status: 202,
                headers: vec![],
                body: Vec::new(),
            },
            "tools/list"
                if r.headers.get("mcp-session-id").map(String::as_str) == Some("sess-1") =>
            {
                FixtureReply::Raw {
                    status: 404,
                    headers: vec![],
                    body: b"session expired".to_vec(),
                }
            }
            "tools/list"
                if r.headers.get("mcp-session-id").map(String::as_str) == Some("sess-2") =>
            {
                rpc_ok(id, echo_tools())
            }
            "DELETE" => FixtureReply::Raw {
                status: 405,
                headers: vec![],
                body: Vec::new(),
            },
            _ => FixtureReply::Raw {
                status: 400,
                headers: vec![],
                body: Vec::new(),
            },
        }
    }
}

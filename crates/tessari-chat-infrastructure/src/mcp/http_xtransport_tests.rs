//! Streamable HTTP tests (http_xtransport_tests).

use super::http::HttpClient;
use super::http_fixture::{
    json_reply_h, rpc_err, rpc_ok, FixtureReply, HttpFixture, RecordedRequest,
};
use super::http_test_common::{fast_http, modern_tools, spec};
use super::session::McpConnection;
use super::stdio::{safe_base_env, StdioClient, StdioSpawnSpec, StdioTimeouts};
use super::stdio_fixture_py::FIXTURE_PY;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_tools_list_follows_cursor_pages_and_caps_and_connection_enum_delegates() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "server/discover" => rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]})),
            "tools/list" => {
                if r.body
                    .get("params")
                    .and_then(|p| p.get("cursor"))
                    .and_then(Value::as_str)
                    == Some("p2")
                {
                    rpc_ok(
                        id,
                        json!({"tools": [{"name": "t_two", "inputSchema": {"type": "object"}}]}),
                    )
                } else {
                    rpc_ok(
                        id,
                        json!({"tools": [{"name": "t_one", "inputSchema": {"type": "object"}}], "nextCursor": "p2"}),
                    )
                }
            }
            "tools/call" => rpc_ok(
                id,
                json!({"content": [{"type": "text", "text": "conn-ok"}]}),
            ),
            _ => rpc_err(id, -32601, "no", None),
        }
    });
    let client = HttpClient::connect(spec(&fx.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("connect failed: {e}"));
    let conn = McpConnection::Http(Arc::new(client));
    assert_eq!(conn.transport_kind(), "streamable-http");
    assert_eq!(conn.protocol_version(), "2026-07-28");
    let tools = conn
        .list_tools()
        .await
        .unwrap_or_else(|e| panic!("conn list failed: {e}"));
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[1].name, "t_two");
    assert_eq!(
        conn.call_tool("t_one", json!({}), None, watch::channel(false).1)
            .await
            .map(|o| o.text),
        Ok("conn-ok".to_string())
    );
    conn.close()
        .await
        .unwrap_or_else(|e| panic!("conn close failed: {e}"));
    assert_eq!(
        fx.requests()
            .iter()
            .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/list"))
            .count(),
        2
    );

    let fx_cap = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        if method == "server/discover" {
            return rpc_ok(id, json!({"supportedVersions": ["2026-07-28"]}));
        }
        if method == "tools/list" {
            return rpc_ok(
                id,
                json!({"tools": [{"name": "page_t", "inputSchema": {"type": "object"}}], "nextCursor": format!("cur-{id}")}),
            );
        }
        rpc_err(id, -32601, "no", None)
    });
    let cap_client = HttpClient::connect(spec(&fx_cap.url, "auto"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("cap connect failed: {e}"));
    assert_eq!(
        cap_client
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("cap list failed: {e}"))
            .len(),
        20
    );
    assert_eq!(
        fx_cap
            .requests()
            .iter()
            .filter(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/list"))
            .count(),
        20
    );
    cap_client.close().await.ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_initialize_sends_initialized_notification_on_http_and_stdio() {
    let fx = HttpFixture::start(|r: &RecordedRequest| {
        let method = r.body.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.body.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "initialize" => json_reply_h(
                200,
                vec![("MCP-Session-Id", "http-hs-sess")],
                &json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"f","version":"1"}}}),
            ),
            "notifications/initialized" => FixtureReply::Raw {
                status: 202,
                headers: vec![],
                body: Vec::new(),
            },
            "tools/list" => rpc_ok(id, json!({"tools": modern_tools()})),
            _ => rpc_err(id, -32601, "no", None),
        }
    });
    let http_client = HttpClient::connect(spec(&fx.url, "legacy"), fast_http())
        .await
        .unwrap_or_else(|e| panic!("HTTP legacy connect failed: {e}"));
    assert_eq!(
        http_client
            .list_tools()
            .await
            .unwrap_or_else(|e| panic!("HTTP legacy list failed: {e}"))
            .len(),
        2
    );
    let http_reqs = fx.requests();
    let init_pos = http_reqs
        .iter()
        .position(|r| r.body.get("method").and_then(Value::as_str) == Some("initialize"))
        .unwrap_or(usize::MAX);
    let inited_pos = http_reqs
        .iter()
        .position(|r| {
            r.body.get("method").and_then(Value::as_str) == Some("notifications/initialized")
        })
        .unwrap_or(usize::MAX);
    let first_list_pos = http_reqs
        .iter()
        .position(|r| r.body.get("method").and_then(Value::as_str) == Some("tools/list"))
        .unwrap_or(usize::MAX);
    assert!(init_pos < inited_pos && inited_pos < first_list_pos);
    assert_eq!(
        http_reqs[inited_pos].body.get("id"),
        None,
        "initialized notification carries no id"
    );

    static DIR_N: AtomicU64 = AtomicU64::new(1);
    let n = DIR_N.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf =
        std::env::temp_dir().join(format!("mcp-http-x-stdio-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("mkdir failed: {e}"));
    let script = dir.join("fixture.py");
    std::fs::write(&script, FIXTURE_PY).unwrap_or_else(|e| panic!("write py failed: {e}"));
    let log = dir.join("events.log");
    std::fs::write(&log, b"").unwrap_or_else(|e| panic!("touch log failed: {e}"));
    let py = std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("python3"))
                .find(|c| c.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("/usr/bin/python3"));
    let sspec = StdioSpawnSpec {
        command: py.to_string_lossy().into_owned(),
        args: vec![
            "-u".to_string(),
            script.to_string_lossy().into_owned(),
            "legacy_32601".to_string(),
            log.to_string_lossy().into_owned(),
        ],
        cwd: Some(dir.to_string_lossy().into_owned()),
        env: BTreeMap::new(),
        protocol: "legacy".to_string(),
    };
    let stdio_client = StdioClient::connect(sspec, StdioTimeouts::default(), safe_base_env())
        .await
        .unwrap_or_else(|e| panic!("stdio legacy connect failed: {e}"));
    assert!(!stdio_client.is_modern() && stdio_client.protocol_version() == "2025-11-25");
    {
        let fut = async {
            let mut iv = tokio::time::interval(Duration::from_millis(10));
            loop {
                if std::fs::read_to_string(&log)
                    .unwrap_or_default()
                    .contains("\"event\": \"initialized\"")
                {
                    break;
                }
                iv.tick().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(3), fut)
            .await
            .unwrap_or_else(|_| panic!("stdio initialized log timeout"));
    }

    let conn_stdio = McpConnection::Stdio(Arc::new(stdio_client));
    assert_eq!(conn_stdio.transport_kind(), "stdio");
    assert_eq!(conn_stdio.list_tools().await.map(|v| v.len()), Ok(3));
    conn_stdio.close().await.ok();
    http_client.close().await.ok();
    let _ = std::fs::remove_dir_all(&dir);
}

//! `McpManager` healthcheck, era probe, lifecycle and process-group teardown tests.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tessari_chat_infrastructure::mcp::stdio::StdioTimeouts;
use tessari_chat_storage::Storage;
use tessari_chat_types::{McpAuthMode, McpServerDraft, McpTransport};

use crate::mcp_manager::{McpHealthState, McpManager};
use crate::mcp_manager_fixtures::{
    event_count, first_pid, gc_pid_from_log, log_text, wait_pid_gone, wait_until, PyDir,
};
use crate::mcp_manager_http_fixture::{LHttpReq, LHttpResp, LoopbackHttp};

fn fast_mgr_timeouts() -> StdioTimeouts {
    StdioTimeouts {
        probe: Duration::from_millis(400),
        init: Duration::from_millis(1_000),
        list: Duration::from_millis(400),
        call: Duration::from_secs(2),
        close_grace: Duration::from_millis(120),
    }
}

fn http_draft(name: &str, url: &str, protocol: &str, auth: McpAuthMode) -> McpServerDraft {
    McpServerDraft {
        name: name.to_string(),
        transport: McpTransport::Http,
        url: Some(url.to_string()),
        protocol: protocol.to_string(),
        auth_mode: auth,
        enabled: true,
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn healthcheck_uses_era_probe_and_tools_list_not_modern_ping() {
    let fx = LoopbackHttp::start(|r: &LHttpReq| {
        let method = r.json.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.json.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "server/discover" => LHttpResp::json(200, &json!({"jsonrpc":"2.0","id":id,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}})),
            "initialize" => LHttpResp::Raw {
                status: 200,
                headers: vec![
                    ("Content-Type".to_string(), "application/json".to_string()),
                    ("MCP-Session-Id".to_string(), "mgr-hc-sess-1".to_string()),
                ],
                body: serde_json::to_vec(&json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"f","version":"1"}}})).unwrap_or_default(),
            },
            "notifications/initialized" => LHttpResp::status_only(202),
            "tools/list" => LHttpResp::json(200, &json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"a","inputSchema":{"type":"object"}},{"name":"b","inputSchema":{"type":"object"}},{"name":"c","inputSchema":{"type":"object"}}]}})),
            "ping" => LHttpResp::json(200, &json!({"jsonrpc":"2.0","id":id,"result":{}})),
            _ => LHttpResp::json(200, &json!({"jsonrpc":"2.0","id":id,"result":{}})),
        }
    });

    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage failed: {e}"));
    let mgr = McpManager::new(storage.mcp_servers()).with_timeouts(fast_mgr_timeouts());

    // Modern HTTP server
    let modern_v = storage
        .mcp_servers()
        .create(http_draft(
            "hc-modern",
            &fx.url("/mcp"),
            "auto",
            McpAuthMode::None,
        ))
        .await
        .unwrap_or_else(|e| panic!("create modern failed: {e}"));
    let h = mgr
        .healthcheck(&modern_v.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck modern failed: {e}"));
    assert_eq!(h.state, McpHealthState::Connected);
    assert_eq!(h.tool_count, 3);
    assert_eq!(h.label(), "Connected");
    assert!(
        h.status_line().contains("Connected (3 tools,") && h.status_line().contains(" ms)"),
        "status line format: {}",
        h.status_line()
    );

    let before_legacy_paths: Vec<String> = fx
        .snapshot()
        .into_iter()
        .map(|r| {
            r.json
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("http")
                .to_string()
        })
        .collect();
    assert!(before_legacy_paths.contains(&"server/discover".to_string()));
    assert!(before_legacy_paths.contains(&"tools/list".to_string()));
    assert!(
        !before_legacy_paths.contains(&"ping".to_string()),
        "modern healthcheck NEVER calls ping"
    );

    // Legacy HTTP server via initialize + tools/list
    let leg_v = storage
        .mcp_servers()
        .create(http_draft(
            "hc-legacy",
            &fx.url("/mcp"),
            "legacy",
            McpAuthMode::None,
        ))
        .await
        .unwrap_or_else(|e| panic!("create legacy failed: {e}"));
    let hl = mgr
        .healthcheck(&leg_v.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck legacy failed: {e}"));
    assert_eq!(hl.state, McpHealthState::Connected);
    let methods_after: Vec<String> = fx
        .snapshot()
        .into_iter()
        .map(|r| {
            r.json
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("http")
                .to_string()
        })
        .collect();
    assert!(methods_after.contains(&"initialize".to_string()));
    assert!(methods_after.contains(&"notifications/initialized".to_string()));
    assert!(!methods_after.contains(&"ping".to_string()));

    // Real stdio child healthcheck -> Connected with tools, then shutdown reaps child
    let py = PyDir::new();
    let mut sd = py.draft_stdio("healthy_modern", true);
    sd.name = "hc-stdio-1".to_string();
    let sv = storage
        .mcp_servers()
        .create(sd)
        .await
        .unwrap_or_else(|e| panic!("create stdio failed: {e}"));
    let hs = mgr
        .healthcheck(&sv.id)
        .await
        .unwrap_or_else(|e| panic!("stdio healthcheck failed: {e}"));
    assert_eq!(hs.state, McpHealthState::Connected);
    assert_eq!(hs.tool_count, 3);
    let child_pid = first_pid(&log_text(&py.log)).unwrap_or(0);
    assert!(child_pid > 0);
    mgr.shutdown()
        .await
        .unwrap_or_else(|e| panic!("shutdown failed: {e}"));
    wait_pid_gone(child_pid).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn healthcheck_timeout_failed_and_disabled_named_test_keeps_enabled_false_and_secret_redacted(
) {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage failed: {e}"));
    let mgr = McpManager::new(storage.mcp_servers()).with_timeouts(fast_mgr_timeouts());

    // Disabled stdio server with hanging tools/list -> Failed timeout, DB enabled stays false, process reaped
    let py = PyDir::new();
    let mut draft = py.draft_stdio("hang_tools", false);
    draft.name = "slow-stdio-disabled".to_string();
    let v = storage
        .mcp_servers()
        .create(draft)
        .await
        .unwrap_or_else(|e| panic!("create failed: {e}"));
    let h = mgr
        .healthcheck_by_name("slow-stdio-disabled")
        .await
        .unwrap_or_else(|e| panic!("healthcheck_by_name failed: {e}"));
    assert_eq!(h.state, McpHealthState::Failed);
    assert!(
        h.detail.contains("timed out"),
        "timeout detail names timeout: {}",
        h.detail
    );
    assert_eq!(h.label(), "Failed");
    let view_after = storage
        .mcp_servers()
        .get(&v.id)
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| panic!("view missing"));
    assert!(
        !view_after.enabled,
        "healthcheck on disabled server never flips enabled flag"
    );
    let pid = first_pid(&log_text(&py.log)).unwrap_or(0);
    assert!(pid > 0);
    wait_pid_gone(pid).await;

    // Failing stdio init with env secret echoed to stderr -> Failed, stderr marker present, secret redacted
    let py2 = PyDir::new();
    let mut d2 = py2.draft_stdio("stderr_fail", false);
    d2.name = "err-stdio".to_string();
    d2.env.insert(
        "MY_SECRET".to_string(),
        "env-super-secret-token-abcdef999".to_string(),
    );
    d2.protocol = "legacy".to_string();
    let v2 = storage
        .mcp_servers()
        .create(d2)
        .await
        .unwrap_or_else(|e| panic!("create failed: {e}"));
    let h2 = mgr
        .healthcheck(&v2.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck call err: {e}"));
    assert_eq!(h2.state, McpHealthState::Failed);
    assert!(
        !h2.detail.contains("env-super-secret-token-abcdef999"),
        "secret leaked in detail: {}",
        h2.detail
    );
    assert!(
        h2.detail.contains("MARKER_STDERR_END"),
        "redacted stderr tail diagnostic included: {}",
        h2.detail
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_enabled_skips_disabled_and_disable_reaps_process_group_grandchildren() {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage failed: {e}"));
    let mgr = McpManager::new(storage.mcp_servers()).with_timeouts(fast_mgr_timeouts());

    let py_on = PyDir::new();
    let mut d_on = py_on.draft_stdio("healthy_modern", true);
    d_on.name = "srv-enabled".to_string();
    let v_on = storage
        .mcp_servers()
        .create(d_on)
        .await
        .unwrap_or_else(|e| panic!("create on failed: {e}"));

    let py_off = PyDir::new();
    let mut d_off = py_off.draft_stdio("healthy_modern", false);
    d_off.name = "srv-disabled".to_string();
    let v_off = storage
        .mcp_servers()
        .create(d_off)
        .await
        .unwrap_or_else(|e| panic!("create off failed: {e}"));

    let list = mgr
        .connect_enabled()
        .await
        .unwrap_or_else(|e| panic!("connect_enabled failed: {e}"));
    assert_eq!(
        list.len(),
        1,
        "connect_enabled connects only enabled servers"
    );
    assert_eq!(list[0].state, McpHealthState::Connected);
    assert_eq!(
        event_count(&log_text(&py_off.log), "start"),
        0,
        "disabled stdio server NEVER spawned"
    );
    assert_eq!(event_count(&log_text(&py_on.log), "start"), 1);
    assert_eq!(
        mgr.get_health(&v_off.id).map(|h| h.state),
        Some(McpHealthState::Disabled)
    );
    assert_eq!(
        mgr.get_health(&v_on.id).map(|h| h.label()),
        Some("Connected")
    );

    // Process-group grandchild tree via tree mode: enable + healthcheck -> disable kills BOTH child and grandchild
    let py_tree = PyDir::new();
    let mut dt = py_tree.draft_stdio("tree", false);
    dt.name = "srv-tree".to_string();
    dt.protocol = "legacy".to_string();
    let vt = storage
        .mcp_servers()
        .create(dt)
        .await
        .unwrap_or_else(|e| panic!("create tree failed: {e}"));
    let ht = mgr
        .healthcheck(&vt.id)
        .await
        .unwrap_or_else(|e| panic!("tree healthcheck failed: {e}"));
    assert_eq!(ht.state, McpHealthState::Connected);
    wait_until("GC_PID line", || {
        gc_pid_from_log(&log_text(&py_tree.log)).is_some()
    })
    .await;
    let ltxt = log_text(&py_tree.log);
    let child_pid = first_pid(&ltxt).unwrap_or(0);
    let gc_pid = gc_pid_from_log(&ltxt).unwrap_or(0);
    assert!(child_pid > 0 && gc_pid > 0);

    let hd = mgr
        .disable(&vt.id)
        .await
        .unwrap_or_else(|e| panic!("disable failed: {e}"));
    assert_eq!(hd.state, McpHealthState::Disabled);
    wait_pid_gone(child_pid).await;
    wait_pid_gone(gc_pid).await;

    // remove_server closes session + deletes row
    mgr.remove_server(&v_on.id)
        .await
        .unwrap_or_else(|e| panic!("remove_server failed: {e}"));
    assert!(storage
        .mcp_servers()
        .get(&v_on.id)
        .await
        .unwrap_or(None)
        .is_none());
    assert!(mgr.get_health(&v_on.id).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn healthcheck_static_header_401_failed_vs_oauth_401_needs_auth_and_concurrent_healthchecks()
{
    let fx = LoopbackHttp::start(|r: &LHttpReq| {
        if r.headers.get("authorization").map(String::as_str)
            == Some("Bearer static-bad-token-987654321")
        {
            return LHttpResp::status_only(401);
        }
        LHttpResp::status_only(401)
    });
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage failed: {e}"));
    let mgr = Arc::new(McpManager::new(storage.mcp_servers()).with_timeouts(fast_mgr_timeouts()));

    let mut static_d = http_draft("static-401", &fx.url("/mcp"), "auto", McpAuthMode::None);
    static_d.headers.insert(
        "Authorization".to_string(),
        "Bearer static-bad-token-987654321".to_string(),
    );
    let sv = storage
        .mcp_servers()
        .create(static_d)
        .await
        .unwrap_or_else(|e| panic!("create static failed: {e}"));
    let hs = mgr
        .healthcheck(&sv.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck static failed: {e}"));
    assert_eq!(
        hs.state,
        McpHealthState::Failed,
        "static Authorization 401 reported Failed, never silently switched to OAuth"
    );
    assert!(
        !hs.detail.contains("static-bad-token-987654321"),
        "static token never leaked in detail: {}",
        hs.detail
    );

    let mut oa = http_draft("oauth-401", &fx.url("/mcp"), "auto", McpAuthMode::OAuth);
    oa.enabled = false;
    let ov = storage
        .mcp_servers()
        .create(oa)
        .await
        .unwrap_or_else(|e| panic!("create oauth failed: {e}"));
    let ho = mgr
        .healthcheck(&ov.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck oauth failed: {e}"));
    assert_eq!(ho.state, McpHealthState::NeedsAuth);
    assert_eq!(ho.label(), "Needs auth");
    assert!(!ho.detail.contains("Bearer"));

    // Concurrent healthchecks on same server do not deadlock and leave consistent map state
    let mut handles = Vec::new();
    for _ in 0..4 {
        let m = Arc::clone(&mgr);
        let id = sv.id.clone();
        handles.push(tokio::spawn(async move { m.healthcheck(&id).await }));
    }
    for h in handles {
        let res = tokio::time::timeout(Duration::from_secs(4), h)
            .await
            .unwrap_or_else(|_| panic!("concurrent healthcheck hung"))
            .unwrap_or_else(|e| panic!("join failed: {e}"));
        assert!(res.is_ok());
    }
    assert_eq!(mgr.list_health().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn healthcheck_http_no_response_times_out_with_bounded_failed_detail() {
    let fx = LoopbackHttp::start(|r: &LHttpReq| {
        assert_eq!(r.method, "POST");
        let _ = &r.raw_body;
        LHttpResp::Hang
    });
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage failed: {e}"));
    let mut t = fast_mgr_timeouts();
    t.probe = Duration::from_millis(200);
    t.list = Duration::from_millis(200);
    let mgr = McpManager::new(storage.mcp_servers()).with_timeouts(t);
    let v = storage
        .mcp_servers()
        .create(http_draft(
            "http-hang",
            &fx.url("/mcp"),
            "auto",
            McpAuthMode::None,
        ))
        .await
        .unwrap_or_else(|e| panic!("create failed: {e}"));
    let h = mgr
        .healthcheck(&v.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck returned transport Err instead of health: {e}"));
    assert_eq!(h.state, McpHealthState::Failed);
    assert!(
        h.detail.contains("timed out"),
        "HTTP timeout detail: {}",
        h.detail
    );
}

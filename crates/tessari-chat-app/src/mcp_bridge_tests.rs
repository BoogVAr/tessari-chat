use std::collections::BTreeMap;

use tessari_chat_storage::mcp_servers::McpServerRecord;
use tessari_chat_types::{McpAuthMode, McpTransport, OAuthClientConfig};
use tessari_chat_ui::mcp_state::McpFormDraft;

use crate::mcp_bridge::{
    form_to_server_draft, merge_form_secret_map, merge_import_mask_map, to_ui_rows,
};
use crate::mcp_manager::{McpHealthState, McpServerHealth};

fn sample_record() -> McpServerRecord {
    McpServerRecord {
        id: "rec-1".to_string(),
        name: "orig".to_string(),
        transport: McpTransport::Stdio,
        command: Some("/usr/bin/python3".to_string()),
        args: vec!["server.py".to_string()],
        cwd: None,
        env: BTreeMap::from([
            ("API_KEY".to_string(), "real-secret-123".to_string()),
            ("REGION".to_string(), "eu".to_string()),
        ]),
        url: None,
        headers: BTreeMap::from([(
            "Authorization".to_string(),
            "Bearer tok-real-999".to_string(),
        )]),
        enabled: false,
        auth_mode: McpAuthMode::None,
        oauth_config: OAuthClientConfig {
            client_secret: Some("client-sec-raw-77".to_string()),
            ..Default::default()
        },
        protocol: "auto".to_string(),
        timeout_ms: Some(15000),
        schema_version: 1,
        created_at_ms: 10,
        updated_at_ms: 20,
    }
}

#[test]
fn mcp_bridge_merge_form_secret_map_keeps_existing_on_blank_or_mask() {
    let existing = BTreeMap::from([
        ("A".to_string(), "raw-a".to_string()),
        ("B".to_string(), "raw-b".to_string()),
        ("C".to_string(), "raw-c".to_string()),
    ]);
    let parsed = BTreeMap::from([
        ("A".to_string(), String::new()),
        ("B".to_string(), "****".to_string()),
        ("NEW".to_string(), "typed-new".to_string()),
        ("LITERAL".to_string(), "****".to_string()),
    ]);
    let merged = merge_form_secret_map(&existing, &parsed);
    assert_eq!(merged.get("A").map(String::as_str), Some("raw-a"));
    assert_eq!(merged.get("B").map(String::as_str), Some("raw-b"));
    assert_eq!(merged.get("NEW").map(String::as_str), Some("typed-new"));
    assert!(!merged.contains_key("C"), "omitted line removes key");
    assert!(
        !merged.contains_key("LITERAL"),
        "literal mask must never be written as new secret"
    );
    assert!(merged.values().all(|v| v != "****"));
}

#[test]
fn mcp_bridge_merge_import_mask_map_substitutes_mask_only() {
    let existing = BTreeMap::from([("K".to_string(), "orig-val".to_string())]);
    let imported = BTreeMap::from([
        ("K".to_string(), "****".to_string()),
        ("EMPTY".to_string(), String::new()),
        ("NEW".to_string(), "****".to_string()),
    ]);
    let merged = merge_import_mask_map(&existing, &imported);
    assert_eq!(merged.get("K").map(String::as_str), Some("orig-val"));
    assert_eq!(merged.get("EMPTY").map(String::as_str), Some(""));
    assert_eq!(merged.get("NEW").map(String::as_str), Some(""));
}

#[test]
fn mcp_bridge_form_to_draft_preserves_secrets_on_non_secret_edit() {
    let rec = sample_record();
    let form = McpFormDraft {
        editing_id: Some(rec.id.clone()),
        name: "renamed-server".to_string(),
        command: "/usr/bin/python3".to_string(),
        args_text: "-u\nserver.py\n".to_string(),
        env_text: "API_KEY=\nREGION=\n".to_string(),
        headers_text: "Authorization: \n".to_string(),
        client_secret: String::new(),
        has_client_secret: true,
        timeout_ms: "45000".to_string(),
        protocol: "legacy".to_string(),
        ..Default::default()
    };
    let draft = form_to_server_draft(&form, Some(&rec))
        .unwrap_or_else(|e| panic!("expected valid draft, got {e}"));
    assert_eq!(draft.name, "renamed-server");
    assert_eq!(
        draft.env.get("API_KEY").map(String::as_str),
        Some("real-secret-123")
    );
    assert_eq!(draft.env.get("REGION").map(String::as_str), Some("eu"));
    assert_eq!(
        draft.headers.get("Authorization").map(String::as_str),
        Some("Bearer tok-real-999")
    );
    assert_eq!(
        draft.oauth_config.client_secret.as_deref(),
        Some("client-sec-raw-77")
    );
    assert_eq!(draft.timeout_ms, Some(45000));
    assert_eq!(draft.protocol, "legacy");
    assert_eq!(draft.args, vec!["-u".to_string(), "server.py".to_string()]);
    assert!(!format!("{draft:?}").contains("real-secret-123"));
}

#[test]
fn mcp_bridge_form_to_draft_http_oauth_fields_and_refusals() {
    let mut rec = sample_record();
    rec.transport = McpTransport::Http;
    rec.command = None;
    rec.url = Some("https://mcp.example.com/mcp".to_string());
    let form = McpFormDraft {
        editing_id: Some(rec.id.clone()),
        name: "remote-oauth".to_string(),
        transport: McpTransport::Http,
        url: "https://mcp.example.com/mcp".to_string(),
        auth_mode: McpAuthMode::OAuth,
        client_id: "my-client-id".to_string(),
        client_secret: "fresh-client-secret".to_string(),
        scope: "tools.read".to_string(),
        callback_port: "54321".to_string(),
        protocol: "2026-07-28".to_string(),
        enabled: true,
        ..Default::default()
    };
    let draft = form_to_server_draft(&form, Some(&rec))
        .unwrap_or_else(|e| panic!("expected http oauth draft: {e}"));
    assert_eq!(draft.transport, McpTransport::Http);
    assert_eq!(draft.auth_mode, McpAuthMode::OAuth);
    assert_eq!(draft.url.as_deref(), Some("https://mcp.example.com/mcp"));
    assert_eq!(
        draft.oauth_config.client_id.as_deref(),
        Some("my-client-id")
    );
    assert_eq!(
        draft.oauth_config.client_secret.as_deref(),
        Some("fresh-client-secret")
    );
    assert_eq!(draft.oauth_config.scope.as_deref(), Some("tools.read"));
    assert_eq!(draft.oauth_config.callback_port, Some(54321));
    assert_eq!(draft.protocol, "2026-07-28");
    assert!(draft.enabled);

    // Blank client_secret on existing record keeps old one even after unrelated edit.
    let unchanged_cs = McpFormDraft {
        client_secret: "****".to_string(),
        ..form.clone()
    };
    let d2 = form_to_server_draft(&unchanged_cs, Some(&rec))
        .unwrap_or_else(|e| panic!("draft failed: {e}"));
    assert_eq!(
        d2.oauth_config.client_secret.as_deref(),
        Some("client-sec-raw-77")
    );

    // Invalid callback port refused with field name and without echoing secret values.
    let bad_port = McpFormDraft {
        callback_port: "99999".to_string(),
        ..form.clone()
    };
    let e = form_to_server_draft(&bad_port, Some(&rec)).expect_err("port refused");
    assert!(e.contains("Callback port"), "got {e}");

    let bad_env = McpFormDraft {
        env_text: "SECRETVALUEWITHOUTEQUALS".to_string(),
        ..form
    };
    let e2 = form_to_server_draft(&bad_env, Some(&rec)).expect_err("env refused");
    assert!(!e2.contains("SECRETVALUEWITHOUTEQUALS"));
}

#[test]
fn mcp_bridge_to_ui_rows_never_leaks_secrets_and_marks_status_text() {
    let rec = sample_record();
    let view = tessari_chat_storage::mcp_servers::McpServerView {
        id: rec.id.clone(),
        name: rec.name.clone(),
        transport: rec.transport,
        command: rec.command.clone(),
        args: rec.args.clone(),
        cwd: None,
        env: BTreeMap::from([("API_KEY".to_string(), "****".to_string())]),
        url: None,
        headers: rec
            .headers
            .keys()
            .map(|k| (k.clone(), "****".to_string()))
            .collect(),
        enabled: true,
        auth_mode: rec.auth_mode,
        oauth_config: OAuthClientConfig {
            client_secret: Some("****".to_string()),
            ..rec.oauth_config.clone()
        },
        protocol: rec.protocol.clone(),
        timeout_ms: rec.timeout_ms,
        schema_version: 1,
        created_at_ms: 10,
        updated_at_ms: 20,
        has_oauth_tokens: false,
    };
    let mut health = BTreeMap::new();
    health.insert(
        rec.id.clone(),
        McpServerHealth {
            server_id: rec.id.clone(),
            server_name: rec.name.clone(),
            state: McpHealthState::Connected,
            tool_count: 3,
            latency_ms: 12,
            detail: "ok".to_string(),
            updated_at_ms: 1,
        },
    );
    let rows = to_ui_rows(vec![view], &health);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status_label, "Connected");
    assert_eq!(rows[0].status_line, "Connected (3 tools, 12 ms)");
    assert!(rows[0].env.values().all(|v| v == "****"));
    assert!(rows[0].has_client_secret);
}

#[test]
fn mcp_bridge_to_ui_rows_enabled_never_reports_disabled_health() {
    let rec = sample_record();
    let view = tessari_chat_storage::mcp_servers::McpServerView {
        id: rec.id.clone(),
        name: rec.name.clone(),
        transport: rec.transport,
        command: rec.command.clone(),
        args: rec.args.clone(),
        cwd: None,
        env: BTreeMap::new(),
        url: rec.url.clone(),
        headers: BTreeMap::new(),
        enabled: true,
        auth_mode: rec.auth_mode,
        oauth_config: rec.oauth_config.clone(),
        protocol: rec.protocol.clone(),
        timeout_ms: rec.timeout_ms,
        schema_version: 1,
        created_at_ms: 10,
        updated_at_ms: 20,
        has_oauth_tokens: false,
    };
    let mut health = BTreeMap::new();
    health.insert(
        rec.id.clone(),
        McpServerHealth {
            server_id: rec.id.clone(),
            server_name: rec.name.clone(),
            state: McpHealthState::Disabled,
            tool_count: 0,
            latency_ms: 0,
            detail: "closed".to_string(),
            updated_at_ms: 1,
        },
    );
    let rows = to_ui_rows(vec![view], &health);
    assert!(rows[0].enabled, "DB enabled flag is preserved on the row");
    assert_eq!(
        rows[0].status_label, "Enabled (not connected)",
        "enabled=true must never be labeled Disabled by stale closed-session health"
    );
}

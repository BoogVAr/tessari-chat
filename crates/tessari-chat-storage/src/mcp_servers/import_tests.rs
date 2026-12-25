//! Tests for MCP import batch upsert atomicity and token-free export.

use std::collections::BTreeMap;

use tessari_chat_types::{McpTransport, MCP_SECRET_MASK};

use super::entity::OAuthTokens;
use super::tests::{expect_err, stdio_draft, test_service, unwrap_ok};

#[tokio::test]
async fn mcp_servers_upsert_import_batch_is_atomic_and_preserves_unrelated_and_tokens() {
    let svc = test_service().await;
    let a = unwrap_ok(svc.create(stdio_draft("keep-a")).await);
    let m = unwrap_ok(svc.create(stdio_draft("update-me")).await);
    let b = unwrap_ok(svc.create(stdio_draft("keep-b")).await);

    // Seed OAuth token on `update-me` to prove upsert preserves it.
    let mut raw_m = unwrap_ok(svc.get_entity_raw(&m.id).await).unwrap_or_else(|| panic!("row m"));
    raw_m.oauth_tokens = Some(OAuthTokens {
        access_token: "tok-keep".to_string(),
        refresh_token: None,
        expires_at_ms: None,
        resource: String::new(),
        issuer: "https://auth.example.com".to_string(),
        client_id: "cid".to_string(),
    });
    unwrap_ok(svc.save_entity_raw(raw_m).await);

    let mut upd_draft = stdio_draft("update-me");
    upd_draft.command = Some("/usr/local/bin/node".to_string());
    upd_draft.args = vec!["server.js".to_string()];
    let mut new_draft = stdio_draft("new-one");
    new_draft.env = BTreeMap::from([("TOKEN".to_string(), "${HOST_TOKEN}".to_string())]);

    let views = unwrap_ok(svc.upsert_import_batch(vec![upd_draft, new_draft]).await);
    assert_eq!(views.len(), 2);
    let all = unwrap_ok(svc.list().await);
    let all_names: Vec<&str> = all.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(
        all_names,
        vec!["keep-a", "keep-b", "new-one", "update-me"],
        "unrelated servers not wiped and names sorted"
    );
    assert_eq!(
        unwrap_ok(svc.get(&a.id).await).unwrap_or_else(|| panic!()),
        a
    );
    assert_eq!(
        unwrap_ok(svc.get(&b.id).await).unwrap_or_else(|| panic!()),
        b
    );

    let updated_m = unwrap_ok(svc.get(&m.id).await).unwrap_or_else(|| panic!("m still same id"));
    assert_eq!(updated_m.command.as_deref(), Some("/usr/local/bin/node"));
    assert_eq!(updated_m.created_at_ms, m.created_at_ms);
    assert!(
        updated_m.has_oauth_tokens,
        "upsert preserved oauth_tokens on updated name"
    );
    assert_eq!(
        updated_m.env.get("API_KEY").map(String::as_str),
        Some(MCP_SECRET_MASK),
        "env replaced and masked"
    );
    // New entry stored literal ${HOST_TOKEN} template, never expanded at import time.
    let new_rec = unwrap_ok(svc.list_records().await)
        .into_iter()
        .find(|r| r.name == "new-one")
        .unwrap_or_else(|| panic!("new-one exists"));
    assert_eq!(
        new_rec.env.get("TOKEN").map(String::as_str),
        Some("${HOST_TOKEN}")
    );

    // Failing second entry in batch leaves DB byte-for-byte equal (Vec<Record> PartialEq).
    let before_records = unwrap_ok(svc.list_records().await);
    let good1 = stdio_draft("would-be-added");
    let mut bad2 = stdio_draft("bad-http");
    bad2.transport = McpTransport::Http;
    bad2.url = Some("not-a-url".to_string());
    let err = expect_err(svc.upsert_import_batch(vec![good1, bad2]).await);
    assert!(
        matches!(err, crate::Error::Validation(ref m) if m.contains("mcp_servers.url")),
        "field error names url: {err}"
    );
    let after_records = unwrap_ok(svc.list_records().await);
    assert_eq!(
        before_records, after_records,
        "failed import changed DB state"
    );

    // Duplicate names inside one batch are refused without partial writes.
    let dup1 = stdio_draft("dup");
    let dup2 = stdio_draft("  dup  ");
    let dup_err = expect_err(svc.upsert_import_batch(vec![dup1, dup2]).await);
    assert!(
        matches!(dup_err, crate::Error::Validation(ref m) if m.contains("duplicate")),
        "batch duplicate named: {dup_err}"
    );
    assert_eq!(before_records, unwrap_ok(svc.list_records().await));
}

#[tokio::test]
async fn mcp_servers_record_to_draft_export_never_exports_oauth_tokens() {
    let storage = match crate::Storage::in_memory().await {
        Ok(s) => s,
        Err(e) => panic!("in_memory failed: {e}"),
    };
    let svc = storage.mcp_servers();
    let created = unwrap_ok(svc.create(stdio_draft("export-test")).await);
    let mut raw = unwrap_ok(svc.get_entity_raw(&created.id).await).unwrap_or_else(|| panic!("row"));
    raw.oauth_tokens = Some(OAuthTokens {
        access_token: "live-access-token-abc123".to_string(),
        refresh_token: Some("live-refresh-token-def456".to_string()),
        expires_at_ms: None,
        resource: String::new(),
        issuer: "https://issuer.example".to_string(),
        client_id: "cid".to_string(),
    });
    unwrap_ok(svc.save_entity_raw(raw).await);
    let rec = unwrap_ok(svc.get_record(&created.id).await).unwrap_or_else(|| panic!("record"));
    let draft = rec.to_draft();
    assert_eq!(
        draft.env.get("API_KEY").map(String::as_str),
        Some("super-secret-env-val"),
        "to_draft keeps real unmasked env"
    );
    let exported = match tessari_chat_infrastructure::mcp::config::export_mcp_json(
        std::slice::from_ref(&draft),
    ) {
        Ok(s) => s,
        Err(e) => panic!("export failed: {e}"),
    };
    assert!(!exported.contains("live-access-token-abc123"));
    assert!(!exported.contains("live-refresh-token-def456"));
    assert!(!exported.contains("access_token") && !exported.contains("refresh_token"));
    assert!(
        exported.contains("super-secret-env-val"),
        "unmasked real values preserved in export"
    );
}

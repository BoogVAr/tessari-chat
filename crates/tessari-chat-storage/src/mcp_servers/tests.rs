//! Tests for MCP servers domain CRUD, reopen durability, masking and `Debug`.

use std::collections::BTreeMap;
use tessari_chat_types::{
    McpAuthMode, McpServerDraft, McpTransport, OAuthClientConfig, MCP_SECRET_MASK,
};

use super::entity::{OAuthTokens, MCP_SERVER_SCHEMA_VERSION};
use crate::mcp_servers::McpServersService;

pub(super) async fn test_service() -> McpServersService {
    match crate::Storage::in_memory().await {
        Ok(s) => s.mcp_servers(),
        Err(e) => panic!("open in_memory storage failed: {e}"),
    }
}

pub(super) fn unwrap_ok<T>(r: crate::Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("unexpected storage error: {e}"),
    }
}

pub(super) fn expect_err(r: crate::Result<impl Sized>) -> crate::Error {
    match r {
        Err(e) => e,
        Ok(_) => panic!("expected error result, got Ok"),
    }
}

pub(super) fn stdio_draft(name: &str) -> McpServerDraft {
    McpServerDraft {
        name: name.to_string(),
        transport: McpTransport::Stdio,
        command: Some("/usr/bin/python3".to_string()),
        args: vec!["-u".to_string(), "server.py".to_string()],
        cwd: Some("/tmp".to_string()),
        env: BTreeMap::from([("API_KEY".to_string(), "super-secret-env-val".to_string())]),
        enabled: false,
        auth_mode: McpAuthMode::None,
        protocol: "auto".to_string(),
        ..McpServerDraft::default()
    }
}

#[tokio::test]
async fn mcp_servers_crud_in_memory_round_trip_and_defaults() {
    let svc = test_service().await;
    let mut draft = stdio_draft("  alpha  ");
    draft.enabled = true;
    draft.timeout_ms = Some(45_000);
    draft.protocol = "2026-07-28".to_string();
    let created = unwrap_ok(svc.create(draft.clone()).await);
    assert_eq!(created.name, "alpha", "name trimmed on save");
    assert!(!created.id.is_empty(), "id generated");
    assert_eq!(created.schema_version, MCP_SERVER_SCHEMA_VERSION);
    assert!(created.enabled);
    assert_eq!(created.timeout_ms, Some(45_000));
    assert_eq!(created.protocol, "2026-07-28");
    assert!(created.created_at_ms > 0 && created.updated_at_ms >= created.created_at_ms);

    let fetched = unwrap_ok(svc.get(&created.id).await);
    assert_eq!(fetched, Some(created.clone()));

    let mut upd = draft.clone();
    upd.name = "beta".to_string();
    upd.command = Some("/usr/bin/node".to_string());
    upd.args = vec!["index.js".to_string()];
    let updated = unwrap_ok(svc.update(&created.id, upd).await);
    assert_eq!(updated.name, "beta");
    assert_eq!(updated.id, created.id);
    assert_eq!(updated.command.as_deref(), Some("/usr/bin/node"));
    assert_eq!(updated.args, vec!["index.js".to_string()]);
    assert_eq!(updated.created_at_ms, created.created_at_ms);
    assert!(updated.updated_at_ms >= created.updated_at_ms);

    unwrap_ok(svc.delete(&created.id).await);
    assert_eq!(unwrap_ok(svc.get(&created.id).await), None);
    assert!(unwrap_ok(svc.list().await).is_empty());
    unwrap_ok(svc.delete(&created.id).await);
}

#[tokio::test]
async fn mcp_servers_validation_and_duplicate_name_refusals() {
    let svc = test_service().await;
    let first = unwrap_ok(svc.create(stdio_draft("alpha")).await);
    let second = unwrap_ok(svc.create(stdio_draft("beta")).await);

    let dup = expect_err(svc.create(stdio_draft(" alpha ")).await);
    match &dup {
        crate::Error::Conflict(msg) => {
            assert!(
                msg.contains("alpha"),
                "conflict names the field value: {msg}"
            );
            assert!(!msg.contains("super-secret-env-val"), "no secret leaked");
        }
        other => panic!("expected Conflict for duplicate name, got {other:?}"),
    }

    // Rename second onto first name -> Conflict; updating second with own name succeeds.
    let mut rename = stdio_draft("alpha");
    let err = expect_err(svc.update(&second.id, rename.clone()).await);
    assert!(
        matches!(err, crate::Error::Conflict(_)),
        "rename collision conflict"
    );
    rename.name = "beta".to_string();
    assert!(svc.update(&second.id, rename).await.is_ok());

    let mut empty_name = stdio_draft("   ");
    let e1 = expect_err(svc.create(empty_name.clone()).await);
    assert!(
        matches!(e1, crate::Error::Validation(ref m) if m.contains("mcp_servers.name")),
        "{e1}"
    );
    empty_name.name = "x".repeat(129);
    assert!(matches!(
        expect_err(svc.create(empty_name).await),
        crate::Error::Validation(_)
    ));

    let mut missing_cmd = stdio_draft("nocmd");
    missing_cmd.command = Some("   ".to_string());
    let e2 = expect_err(svc.create(missing_cmd).await);
    assert!(
        matches!(e2, crate::Error::Validation(ref m) if m.contains("mcp_servers.command")),
        "{e2}"
    );

    let mut bad_url = stdio_draft("badhttp");
    bad_url.transport = McpTransport::Http;
    bad_url.url = Some("ftp://example.com/mcp".to_string());
    let e3 = expect_err(svc.create(bad_url.clone()).await);
    assert!(
        matches!(e3, crate::Error::Validation(ref m) if m.contains("mcp_servers.url")),
        "{e3}"
    );
    bad_url.url = None;
    assert!(matches!(
        expect_err(svc.create(bad_url.clone()).await),
        crate::Error::Validation(_)
    ));
    bad_url.url = Some("https://example.com/mcp".to_string());
    assert!(svc.create(bad_url).await.is_ok());

    let mut bad_proto = stdio_draft("proto");
    bad_proto.protocol = "1999-01-01".to_string();
    assert!(matches!(
        expect_err(svc.create(bad_proto).await),
        crate::Error::Validation(_)
    ));

    let mut missing_upd = stdio_draft("ghost");
    missing_upd.name = "ghost".to_string();
    assert!(matches!(
        expect_err(svc.update("does-not-exist", missing_upd).await),
        crate::Error::NotFound(_)
    ));
    let names: Vec<String> = unwrap_ok(svc.list().await)
        .into_iter()
        .map(|v| v.name)
        .collect();
    assert_eq!(
        names,
        vec![
            "alpha".to_string(),
            "badhttp".to_string(),
            "beta".to_string()
        ],
        "refused creates did not touch DB"
    );
    assert!(unwrap_ok(svc.get(&first.id).await).is_some());
}

#[tokio::test]
async fn mcp_servers_views_and_debug_redact_secrets_and_tokens() {
    let storage = match crate::Storage::in_memory().await {
        Ok(s) => s,
        Err(e) => panic!("in_memory failed: {e}"),
    };
    let svc = storage.mcp_servers();

    let mut draft = stdio_draft("secrets");
    draft.headers = BTreeMap::from([("Authorization".to_string(), "bearer-token-123".to_string())]);
    draft.auth_mode = McpAuthMode::OAuth;
    draft.oauth_config = OAuthClientConfig {
        client_id: Some("client-public-id".to_string()),
        client_secret: Some("oauth-client-secret-999".to_string()),
        scope: Some("tools:read".to_string()),
        ..OAuthClientConfig::default()
    };
    let created = unwrap_ok(svc.create(draft.clone()).await);

    // Store OAuth tokens directly via repository to verify preservation and hiding.
    let mut raw_entity =
        unwrap_ok(svc.get_entity_raw(&created.id).await).unwrap_or_else(|| panic!("row exists"));
    raw_entity.oauth_tokens = Some(OAuthTokens {
        access_token: "mcp-access-token-777".to_string(),
        refresh_token: Some("mcp-refresh-token-888".to_string()),
        expires_at_ms: Some(1_900_000_000_000),
        resource: String::new(),
        issuer: "https://auth.example.com".to_string(),
        client_id: "client-public-id".to_string(),
    });
    unwrap_ok(svc.save_entity_raw(raw_entity).await);

    let view = unwrap_ok(svc.get(&created.id).await).unwrap_or_else(|| panic!("view exists"));
    assert_eq!(
        view.env.get("API_KEY").map(String::as_str),
        Some(MCP_SECRET_MASK)
    );
    assert_eq!(
        view.headers.get("Authorization").map(String::as_str),
        Some(MCP_SECRET_MASK)
    );
    assert_eq!(
        view.oauth_config.client_secret.as_deref(),
        Some(MCP_SECRET_MASK)
    );
    assert_eq!(
        view.oauth_config.client_id.as_deref(),
        Some("client-public-id")
    );
    assert!(view.has_oauth_tokens);

    let view_json = match serde_json::to_string(&view) {
        Ok(s) => s,
        Err(e) => panic!("serialize view failed: {e}"),
    };
    for secret in [
        "super-secret-env-val",
        "bearer-token-123",
        "oauth-client-secret-999",
        "mcp-access-token-777",
        "mcp-refresh-token-888",
        "access_token",
        "refresh_token",
    ] {
        assert!(
            !view_json.contains(secret),
            "view JSON leaked {secret}: {view_json}"
        );
    }

    // Update preserves stored OAuth tokens internally.
    let mut update = draft.clone();
    update.timeout_ms = Some(90_000);
    let updated_view = unwrap_ok(svc.update(&created.id, update).await);
    assert!(
        updated_view.has_oauth_tokens,
        "update preserved oauth_tokens"
    );
    let after_entity = unwrap_ok(svc.get_entity_raw(&created.id).await)
        .unwrap_or_else(|| panic!("row after update"));
    assert_eq!(
        after_entity
            .oauth_tokens
            .as_ref()
            .map(|t| t.refresh_token.as_deref()),
        Some(Some("mcp-refresh-token-888")),
    );

    // Internal record carries values for connect but redacts them in Debug.
    let record = unwrap_ok(svc.get_record(&created.id).await).unwrap_or_else(|| panic!("record"));
    assert_eq!(
        record.env.get("API_KEY").map(String::as_str),
        Some("super-secret-env-val")
    );
    for text in [
        format!("{:?}", view),
        format!("{:?}", record),
        format!("{:?}", draft),
        format!("{:?}", after_entity),
    ] {
        for secret in [
            "super-secret-env-val",
            "bearer-token-123",
            "oauth-client-secret-999",
            "mcp-access-token-777",
            "mcp-refresh-token-888",
        ] {
            assert!(!text.contains(secret), "Debug output leaked secret: {text}");
        }
    }
}

#[tokio::test]
async fn mcp_servers_open_tessarikv_reopen_survives_and_existing_storage_works() {
    let dir = std::env::temp_dir().join(format!("tessari-mcp-reopen-{}", uuid::Uuid::new_v4()));
    let id;
    {
        let storage = match crate::Storage::open_tessarikv(&dir).await {
            Ok(s) => s,
            Err(e) => panic!("open storage failed: {e}"),
        };
        // Existing domains still work on fresh keyspace list.
        let _chat = match storage
            .chats()
            .create_chat(Some("mcp-coexist".to_string()), None)
            .await
        {
            Ok(c) => c,
            Err(e) => panic!("create chat failed: {e}"),
        };
        let created = unwrap_ok(storage.mcp_servers().create(stdio_draft("durable")).await);
        id = created.id;
        drop(storage);
    }
    {
        // Dropping the first handle releases the lock asynchronously when the
        // engine's background log writer exits; `locked` is documented retryable
        // after close (tessarikv 0.2.0 ref 08). Bounded 5s retry via interval, never thread delays.
        let reopen_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(20));
        let storage2 = loop {
            tick.tick().await;
            match crate::Storage::open_tessarikv(&dir).await {
                Ok(s) => break s,
                Err(e) => {
                    let locked = e.to_string().contains("locked");
                    if !locked || tokio::time::Instant::now() >= reopen_deadline {
                        panic!("reopen storage failed (locked={locked}): {e}");
                    }
                }
            }
        };
        let views = unwrap_ok(storage2.mcp_servers().list().await);
        assert_eq!(views.len(), 1, "server persisted across reopen");
        assert_eq!(views[0].id, id);
        assert_eq!(views[0].name, "durable");
        assert_eq!(
            views[0].env.get("API_KEY").map(String::as_str),
            Some(MCP_SECRET_MASK)
        );
        let recs = unwrap_ok(storage2.mcp_servers().list_records().await);
        assert_eq!(recs.len(), 1);
        assert_eq!(
            recs[0].env.get("API_KEY").map(String::as_str),
            Some("super-secret-env-val")
        );
        unwrap_ok(storage2.mcp_servers().delete(&id).await);
        assert!(unwrap_ok(storage2.mcp_servers().list().await).is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_servers_concurrent_create_same_name_allows_exactly_one() {
    let storage = match crate::Storage::in_memory().await {
        Ok(s) => s,
        Err(e) => panic!("in_memory failed: {e}"),
    };
    let svc_a = storage.mcp_servers();
    let svc_b = storage.mcp_servers();
    let (ra, rb) = tokio::join!(
        svc_a.create(stdio_draft("racer")),
        svc_b.create(stdio_draft("racer")),
    );
    let oks = usize::from(ra.is_ok()) + usize::from(rb.is_ok());
    assert_eq!(
        oks, 1,
        "exactly one concurrent create wins: ra={ra:?} rb={rb:?}"
    );
    let loser_err = if let Err(e) = ra {
        e
    } else {
        match rb {
            Err(e) => e,
            Ok(_) => panic!("both creates succeeded"),
        }
    };
    assert!(
        matches!(loser_err, crate::Error::Conflict(_)),
        "loser gets Conflict, got {loser_err}"
    );
    assert_eq!(unwrap_ok(svc_a.list().await).len(), 1);
}

//! OAuth token storage round-trip, clear and view-leak tests on real TessariKV.

use tessari_chat_types::{McpAuthMode, McpOAuthTokens, McpServerDraft, McpTransport};

use crate::Storage;

fn http_draft(name: &str) -> McpServerDraft {
    McpServerDraft {
        name: name.to_string(),
        transport: McpTransport::Http,
        command: None,
        args: Vec::new(),
        cwd: None,
        env: std::collections::BTreeMap::new(),
        url: Some("http://127.0.0.1:9876/mcp".to_string()),
        headers: std::collections::BTreeMap::new(),
        enabled: false,
        auth_mode: McpAuthMode::OAuth,
        oauth_config: Default::default(),
        protocol: "auto".to_string(),
        timeout_ms: None,
    }
}

fn sample_tokens() -> McpOAuthTokens {
    McpOAuthTokens {
        access_token: "at-secret-access-token-987654321".to_string(),
        refresh_token: Some("rt-secret-refresh-token-987654321".to_string()),
        expires_at_ms: Some(1_800_000_000_000),
        resource: "http://127.0.0.1:9876/mcp".to_string(),
        issuer: "http://127.0.0.1:9999/issuer-a".to_string(),
        client_id: "client-id-1".to_string(),
    }
}

#[tokio::test]
async fn oauth_tokens_round_trip_update_and_clear_never_leak_into_views() {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("in-memory storage failed: {e}"));
    let svc = storage.mcp_servers();
    let view = svc
        .create(http_draft("oauth-srv"))
        .await
        .unwrap_or_else(|e| panic!("create failed: {e}"));
    assert!(!view.has_oauth_tokens);

    let tokens = sample_tokens();
    svc.set_oauth_tokens(&view.id, Some(tokens.clone()))
        .await
        .unwrap_or_else(|e| panic!("set tokens failed: {e}"));
    let got = svc
        .get_oauth_tokens(&view.id)
        .await
        .unwrap_or_else(|e| panic!("get tokens failed: {e}"));
    assert_eq!(got, Some(tokens.clone()));
    let tok_dbg = format!("{tokens:?}");
    assert!(
        !tok_dbg.contains("at-secret-access-token-987654321")
            && !tok_dbg.contains("rt-secret-refresh-token-987654321")
    );

    let view_after = svc
        .get(&view.id)
        .await
        .unwrap_or_else(|e| panic!("get view failed: {e}"))
        .unwrap_or_else(|| panic!("view missing"));
    assert!(view_after.has_oauth_tokens);
    let view_json = serde_json::to_string(&view_after).unwrap_or_default();
    assert!(
        !view_json.contains("at-secret-access-token-987654321")
            && !view_json.contains("rt-secret-refresh-token-987654321")
    );

    // Rotated refresh token replaces old; issuer and client_id preserved
    let mut rotated = tokens.clone();
    rotated.access_token = "at-secret-access-token-rotated-111222333".to_string();
    rotated.refresh_token = Some("rt-secret-refresh-token-rotated-444555666".to_string());
    svc.set_oauth_tokens(&view.id, Some(rotated.clone()))
        .await
        .unwrap_or_else(|e| panic!("rotate failed: {e}"));
    assert_eq!(
        svc.get_oauth_tokens(&view.id).await.unwrap_or(None),
        Some(rotated)
    );

    // Update config via update() preserves stored tokens
    let mut d = http_draft("oauth-srv");
    d.enabled = true;
    svc.update(&view.id, d)
        .await
        .unwrap_or_else(|e| panic!("config update failed: {e}"));
    let kept = svc.get_oauth_tokens(&view.id).await.unwrap_or(None);
    assert_eq!(
        kept.map(|t| t.access_token),
        Some("at-secret-access-token-rotated-111222333".to_string())
    );

    // Clear tokens (logout)
    svc.set_oauth_tokens(&view.id, None)
        .await
        .unwrap_or_else(|e| panic!("clear failed: {e}"));
    assert_eq!(svc.get_oauth_tokens(&view.id).await.unwrap_or(None), None);
    let v_clear = svc
        .get(&view.id)
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| panic!("view missing after clear"));
    assert!(!v_clear.has_oauth_tokens);
}

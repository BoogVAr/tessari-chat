//! OAuth client registration priority and token refresh loopback mock tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tessari_chat_types::OAuthClientConfig;

use super::error::McpError;
use super::oauth::OAuthClient;
use super::oauth_flow_test_common::{
    as_meta_with, read_slot, sample_tokens, slot, user_cfg, write_slot,
};
use super::oauth_mock_as::{MockAsServer, MockResp};
use super::oauth_types::TokenResponse;

fn meta_with_reg(origin: &str, cimd_supported: bool, with_register: bool) -> Value {
    let mut extra = json!({"client_id_metadata_document_supported": cimd_supported});
    if with_register {
        extra["registration_endpoint"] = json!(format!("{origin}/register"));
    }
    let mut m = as_meta_with(origin, extra);
    if !with_register {
        if let Some(o) = m.as_object_mut() {
            o.remove("registration_endpoint");
        }
    }
    m
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn registration_priority_dcr_body_client_id_cache_cimd_and_manual_prompt() {
    let origin_s = slot();
    let origin_c = Arc::clone(&origin_s);
    let fx = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c);
        match r.path.as_str() {
            "/.well-known/oauth-authorization-server" => {
                MockResp::json(200, &meta_with_reg(&origin, true, true))
            }
            "/register" => MockResp::json(
                201,
                &json!({"client_id": "dcr-client-abc-123", "client_secret": "dcr-client-secret-456"}),
            ),
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s, fx.origin.clone());
    let client = OAuthClient::new();

    // DCR chosen when user client_id None and CIMD not configured -> DCR body fields exact, second flow reuses client_id from cache
    let cfg = OAuthClientConfig::default();
    let flow1 = client
        .start_authorization(&fx.url("/mcp"), &cfg, None, None)
        .await
        .unwrap_or_else(|e| panic!("DCR start_authorization 1 failed: {e}"));
    let flow1_redirect = flow1.redirect_uri().to_string();
    let regs: Vec<_> = fx
        .requests()
        .into_iter()
        .filter(|r| r.path == "/register")
        .collect();
    assert_eq!(regs.len(), 1, "exactly 1 DCR /register POST");
    let body: Value = serde_json::from_str(&regs[0].body).unwrap_or(Value::Null);
    assert_eq!(
        body.get("application_type").and_then(Value::as_str),
        Some("native")
    );
    assert_eq!(
        body.get("token_endpoint_auth_method")
            .and_then(Value::as_str),
        Some("none")
    );
    assert_eq!(
        body.get("redirect_uris")
            .and_then(|v| v.get(0))
            .and_then(Value::as_str),
        Some(flow1_redirect.as_str())
    );
    let grants: Vec<&str> = body
        .get("grant_types")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(
        grants.contains(&"authorization_code") && grants.contains(&"refresh_token"),
        "DCR grants include authorization_code and refresh_token"
    );
    drop(flow1);

    let flow2 = client
        .start_authorization(&fx.url("/mcp"), &cfg, None, None)
        .await
        .unwrap_or_else(|e| panic!("DCR start_authorization 2 failed: {e}"));
    assert_eq!(
        fx.count_path("/register"),
        1,
        "DCR client_id reused from cache for same issuer/redirect"
    );
    drop(flow2);

    // User client_id priority -> 0 register calls even when DCR and CIMD advertised
    let f_user = client
        .start_authorization(&fx.url("/mcp"), &user_cfg("my-pre-reg-cid-77"), None, None)
        .await
        .unwrap_or_else(|e| panic!("user client_id start failed: {e}"));
    let u_auth: reqwest::Url =
        reqwest::Url::parse(f_user.auth_url()).unwrap_or_else(|e| panic!("bad auth url: {e}"));
    let u_params: std::collections::BTreeMap<_, _> = u_auth
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        u_params.get("client_id").map(String::as_str),
        Some("my-pre-reg-cid-77")
    );
    drop(f_user);
    assert_eq!(
        fx.count_path("/register"),
        1,
        "user client_id does not call /register"
    );

    // CIMD advertised + https client_metadata_url -> client_id == CIMD URL and 0 /register calls
    let cimd_cfg = OAuthClientConfig {
        client_metadata_url: Some("https://app.example.com/cimd-doc.json".to_string()),
        ..Default::default()
    };
    let f_cimd = client
        .start_authorization(&fx.url("/mcp"), &cimd_cfg, None, None)
        .await
        .unwrap_or_else(|e| panic!("CIMD start failed: {e}"));
    let c_auth: reqwest::Url =
        reqwest::Url::parse(f_cimd.auth_url()).unwrap_or_else(|e| panic!("bad auth url: {e}"));
    let c_params: std::collections::BTreeMap<_, _> = c_auth
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        c_params.get("client_id").map(String::as_str),
        Some("https://app.example.com/cimd-doc.json")
    );
    drop(f_cimd);
    assert_eq!(
        fx.count_path("/register"),
        1,
        "CIMD path does not call DCR /register"
    );

    // Manual prompt when NO client_id, no CIMD and no registration_endpoint
    let origin_s3 = slot();
    let origin_c3 = Arc::clone(&origin_s3);
    let fxm = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c3);
        if r.path == "/.well-known/oauth-authorization-server" {
            return MockResp::json(200, &meta_with_reg(&origin, false, false));
        }
        MockResp::status_only(404)
    });
    write_slot(&origin_s3, fxm.origin.clone());
    let err = match client
        .start_authorization(&fxm.url("/mcp"), &OAuthClientConfig::default(), None, None)
        .await
    {
        Err(e) => e,
        Ok(f) => {
            drop(f);
            panic!("expected manual client_id prompt error");
        }
    };
    assert!(
        matches!(err, McpError::OAuth { .. }) && err.to_string().contains("client_id"),
        "error names client_id next step: {err}"
    );
    assert_eq!(fxm.count_path("/register"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_refresh_rotation_keep_old_and_invalid_grant_no_retry() {
    let origin_s = slot();
    let origin_c = Arc::clone(&origin_s);
    let token_calls = Arc::new(AtomicUsize::new(0));
    let tc_c = Arc::clone(&token_calls);
    let fx = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c);
        match r.path.as_str() {
            "/.well-known/oauth-authorization-server" => {
                MockResp::json(200, &as_meta_with(&origin, json!({})))
            }
            "/token" => {
                let n = tc_c.fetch_add(1, Ordering::SeqCst) + 1;
                if r.form.get("grant_type").map(String::as_str) != Some("refresh_token") {
                    return MockResp::json(400, &json!({"error": "unsupported_grant_type"}));
                }
                match n {
                    1 => MockResp::json(
                        200,
                        &json!({
                            "access_token": "at-rotated-new-AAAA11112222",
                            "token_type": "Bearer",
                            "expires_in": 120,
                            "refresh_token": "rt-rotated-new-BBBB33334444"
                        }),
                    ),
                    2 => MockResp::json(
                        200,
                        &json!({
                            "access_token": "at-second-CCCC55556666",
                            "token_type": "Bearer",
                            "expires_in": 120
                        }),
                    ),
                    _ => MockResp::json(
                        400,
                        &json!({"error": "invalid_grant", "error_description": "grant revoked"}),
                    ),
                }
            }
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s, fx.origin.clone());
    let client = OAuthClient::new();
    let mut current = sample_tokens(&fx.origin);
    current.client_id = "client-bind-id-1".to_string();
    current.resource =
        super::oauth_pkce::canonical_resource_uri(&fx.url("/mcp")).unwrap_or_default();
    let cfg = OAuthClientConfig::default();

    let r1 = client
        .refresh_tokens(&current, &fx.url("/mcp"), &cfg)
        .await
        .unwrap_or_else(|e| panic!("refresh 1 failed: {e}"));
    assert_eq!(r1.access_token, "at-rotated-new-AAAA11112222");
    assert_eq!(
        r1.refresh_token.as_deref(),
        Some("rt-rotated-new-BBBB33334444"),
        "rotated refresh token stored"
    );
    assert_eq!(r1.issuer, current.issuer);
    assert_eq!(r1.client_id, "client-bind-id-1");
    assert!(r1.expires_at_ms.is_some());

    let r2 = client
        .refresh_tokens(&r1, &fx.url("/mcp"), &cfg)
        .await
        .unwrap_or_else(|e| panic!("refresh 2 failed: {e}"));
    assert_eq!(r2.access_token, "at-second-CCCC55556666");
    assert_eq!(
        r2.refresh_token.as_deref(),
        Some("rt-rotated-new-BBBB33334444"),
        "prior refresh token KEPT when AS omits refresh_token in response"
    );

    let err3 = match client.refresh_tokens(&r2, &fx.url("/mcp"), &cfg).await {
        Err(e) => e,
        Ok(_) => panic!("expected invalid_grant error on refresh 3"),
    };
    assert!(
        err3.to_string().contains("invalid_grant"),
        "reason names invalid_grant: {err3}"
    );
    assert_eq!(
        token_calls.load(Ordering::SeqCst),
        3,
        "invalid_grant refresh NOT retried (exactly 3 refresh calls total)"
    );

    for r in fx.requests().iter().filter(|r| r.path == "/token") {
        assert!(
            r.query.is_empty(),
            "refresh token sent only in POST form body, never URL query"
        );
    }
    let tr = TokenResponse {
        access_token: "at-secret-tok-xyz".to_string(),
        token_type: Some("Bearer".to_string()),
        expires_in: Some(60),
        refresh_token: Some("rt-secret-ref-xyz".to_string()),
    };
    let dbg = format!("{tr:?}");
    assert!(
        !dbg.contains("at-secret-tok-xyz") && !dbg.contains("rt-secret-ref-xyz"),
        "TokenResponse Debug redacts secrets"
    );
}

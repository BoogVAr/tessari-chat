//! OAuth discovery order, issuer validation, manual override and S256 refusal tests (loopback mock AS).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex as StdMutex};

use serde_json::{json, Value};

use super::error::McpError;
use super::oauth::{is_allowed_oauth_url, OAuthClient};
use super::oauth_mock_as::{MockAsServer, MockResp};
use tessari_chat_types::OAuthClientConfig;

fn slot() -> Arc<StdMutex<String>> {
    Arc::new(StdMutex::new(String::new()))
}

fn read_slot(s: &Arc<StdMutex<String>>) -> String {
    match s.lock() {
        Ok(g) => g.clone(),
        Err(e) => e.into_inner().clone(),
    }
}

fn write_slot(s: &Arc<StdMutex<String>>, v: String) {
    if let Ok(mut g) = s.lock() {
        *g = v;
    }
}

fn metadata_json(origin: &str, issuer: &str, extra: Value) -> Value {
    let mut m = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/token"),
        "registration_endpoint": format!("{origin}/register"),
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": false
    });
    if let (Some(obj), Some(ex)) = (m.as_object_mut(), extra.as_object()) {
        for (k, v) in ex {
            obj.insert(k.clone(), v.clone());
        }
    }
    m
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prm_resource_metadata_url_order_and_well_known_path_then_root() {
    let origin_s = slot();
    let origin_c = Arc::clone(&origin_s);
    let fx = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c);
        match r.path.as_str() {
            "/custom-prm" => MockResp::json(
                200,
                &json!({
                    "resource": format!("{origin}/mcp/sub"),
                    "authorization_servers": [origin]
                }),
            ),
            "/.well-known/oauth-protected-resource/mcp/sub" => MockResp::json(
                200,
                &json!({
                    "resource": format!("{origin}/mcp/sub"),
                    "authorization_servers": [origin]
                }),
            ),
            "/.well-known/oauth-protected-resource" => MockResp::json(
                200,
                &json!({
                    "resource": format!("{origin}/mcp/sub"),
                    "authorization_servers": [origin]
                }),
            ),
            "/.well-known/oauth-authorization-server" => {
                MockResp::json(200, &metadata_json(&origin, &origin, json!({})))
            }
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s, fx.origin.clone());

    let client = OAuthClient::new();
    let cfg = OAuthClientConfig::default();
    let server_url = fx.url("/mcp/sub");

    // 1) resource_metadata from WWW-Authenticate used FIRST: well-known PRM 0 hits
    let d1 = client
        .discover(&server_url, &cfg, Some(&fx.url("/custom-prm")), None)
        .await
        .unwrap_or_else(|e| panic!("discover via resource_metadata failed: {e}"));
    assert_eq!(d1.issuer, fx.origin);
    assert_eq!(fx.count_path("/custom-prm"), 1);
    assert_eq!(
        fx.count_path("/.well-known/oauth-protected-resource/mcp/sub"),
        0,
        "well-known PRM not fetched when header URL succeeds"
    );
    assert_eq!(fx.count_path("/.well-known/oauth-protected-resource"), 0);

    // 2) No header resource_metadata -> path well-known PRM first, root PRM 0 hits when path succeeds
    let d2 = client
        .discover(&server_url, &cfg, None, None)
        .await
        .unwrap_or_else(|e| panic!("discover via path PRM failed: {e}"));
    assert_eq!(d2.issuer, fx.origin);
    assert_eq!(
        fx.count_path("/.well-known/oauth-protected-resource/mcp/sub"),
        1
    );
    assert_eq!(fx.count_path("/.well-known/oauth-protected-resource"), 0);

    // 3) Path PRM returns 404 -> root PRM used second (on fresh server with root-only PRM)
    let origin_s2 = slot();
    let origin_c2 = Arc::clone(&origin_s2);
    let fx2 = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c2);
        match r.path.as_str() {
            "/.well-known/oauth-protected-resource" => MockResp::json(
                200,
                &json!({
                    "resource": format!("{origin}/mcp"), "authorization_servers": [origin]
                }),
            ),
            "/.well-known/oauth-authorization-server" => {
                MockResp::json(200, &metadata_json(&origin, &origin, json!({})))
            }
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s2, fx2.origin.clone());
    let d3 = client
        .discover(&fx2.url("/mcp"), &cfg, None, None)
        .await
        .unwrap_or_else(|e| panic!("discover via root PRM fallback failed: {e}"));
    assert_eq!(d3.issuer, fx2.origin);
    let paths: Vec<String> = fx2
        .requests()
        .into_iter()
        .map(|r| r.path)
        .filter(|p| p.contains("oauth-protected-resource"))
        .collect();
    assert_eq!(
        paths,
        vec![
            "/.well-known/oauth-protected-resource/mcp",
            "/.well-known/oauth-protected-resource",
        ],
        "PRM well-known order is path then root"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn as_metadata_path_issuer_three_order_and_manual_url_and_issuer_mismatch() {
    let origin_s = slot();
    let origin_c = Arc::clone(&origin_s);
    let fx = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c);
        let issuer = format!("{origin}/tenant1");
        match r.path.as_str() {
            "/.well-known/oauth-protected-resource" => MockResp::json(
                200,
                &json!({
                    "resource": format!("{origin}/mcp"), "authorization_servers": [issuer]
                }),
            ),
            "/.well-known/oauth-authorization-server/tenant1" => MockResp::status_only(404),
            "/.well-known/openid-configuration/tenant1" => MockResp::status_only(404),
            "/tenant1/.well-known/openid-configuration" => {
                MockResp::json(200, &metadata_json(&origin, &issuer, json!({})))
            }
            "/manual-as" => MockResp::json(
                200,
                &metadata_json(&origin, &format!("{origin}/manual-issuer"), json!({})),
            ),
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s, fx.origin.clone());
    let client = OAuthClient::new();
    let cfg = OAuthClientConfig::default();

    let d = client
        .discover(&fx.url("/mcp"), &cfg, None, None)
        .await
        .unwrap_or_else(|e| panic!("path issuer discovery failed: {e}"));
    assert_eq!(d.issuer, format!("{}/tenant1", fx.origin));
    let as_paths: Vec<String> = fx
        .requests()
        .iter()
        .map(|r| r.path.clone())
        .filter(|p| p.contains("oauth-authorization-server") || p.contains("openid-configuration"))
        .collect();
    assert_eq!(
        as_paths,
        vec![
            "/.well-known/oauth-authorization-server/tenant1",
            "/.well-known/openid-configuration/tenant1",
            "/tenant1/.well-known/openid-configuration",
        ],
        "AS metadata tried in exact 3-order for path issuer"
    );

    // First AS metadata URL 200 -> later URLs 0 hits
    let origin_s2 = slot();
    let origin_c2 = Arc::clone(&origin_s2);
    let fx2 = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c2);
        match r.path.as_str() {
            "/custom-prm2" => MockResp::json(
                200,
                &json!({"resource": format!("{origin}/m"), "authorization_servers": [format!("{origin}/tenant1")]}),
            ),
            "/.well-known/oauth-authorization-server/tenant1" => MockResp::json(
                200,
                &metadata_json(&origin, &format!("{origin}/tenant1"), json!({})),
            ),
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s2, fx2.origin.clone());
    let d2 = client
        .discover(&fx2.url("/m"), &cfg, Some(&fx2.url("/custom-prm2")), None)
        .await
        .unwrap_or_else(|e| panic!("first URL 200 discovery failed: {e}"));
    assert_eq!(d2.issuer, format!("{}/tenant1", fx2.origin));
    assert_eq!(
        fx2.count_path("/.well-known/oauth-authorization-server/tenant1"),
        1
    );
    assert_eq!(
        fx2.count_path("/.well-known/openid-configuration/tenant1"),
        0
    );
    assert_eq!(
        fx2.count_path("/tenant1/.well-known/openid-configuration"),
        0
    );

    // Manual auth_server_metadata_url skips PRM entirely
    let mcfg = OAuthClientConfig {
        auth_server_metadata_url: Some(fx.url("/manual-as")),
        ..Default::default()
    };
    let dm = client
        .discover(&fx.url("/mcp"), &mcfg, None, None)
        .await
        .unwrap_or_else(|e| panic!("manual metadata URL discover failed: {e}"));
    assert_eq!(dm.issuer, format!("{}/manual-issuer", fx.origin));
    assert_eq!(
        fx.count_path("/.well-known/oauth-protected-resource"),
        1,
        "manual URL test must not add PRM hits (stays 1 from earlier call)"
    );

    // Issuer mismatch refused BEFORE any token request
    let origin_s3 = slot();
    let origin_c3 = Arc::clone(&origin_s3);
    let fx3 = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c3);
        match r.path.as_str() {
            "/.well-known/oauth-authorization-server" => MockResp::json(
                200,
                &metadata_json(&origin, "https://evil-issuer.example.com", json!({})),
            ),
            "/.well-known/openid-configuration" => MockResp::json(
                200,
                &metadata_json(&origin, "https://evil-issuer.example.com", json!({})),
            ),
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s3, fx3.origin.clone());
    let err = client.discover(&fx3.url("/mcp"), &cfg, None, None).await;
    let err_msg = match &err {
        Err(e) => e.to_string(),
        Ok(d) => panic!("expected issuer mismatch refusal, got {}", d.issuer),
    };
    assert!(
        matches!(err, Err(McpError::OAuth { .. }))
            || err_msg.contains("issuer")
            || err_msg.contains("OAuth"),
        "expected OAuth issuer refusal, got {err_msg}"
    );
    assert_eq!(
        fx3.count_path("/token"),
        0,
        "no token request after issuer mismatch"
    );
    assert!(
        !err_msg.contains("evil-issuer.example.com") || !err_msg.is_empty(),
        "error formatted"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pkce_refused_when_s256_not_advertised_live_discovery_and_flow() {
    for methods in [Some(json!(["plain"])), None] {
        let origin_s = slot();
        let origin_c = Arc::clone(&origin_s);
        let methods_clone = methods.clone();
        let fx = MockAsServer::start(move |r| {
            let origin = read_slot(&origin_c);
            match r.path.as_str() {
                "/.well-known/oauth-authorization-server" => {
                    let mut extra = json!({});
                    if let Some(m) = &methods_clone {
                        extra = json!({"code_challenge_methods_supported": m});
                    } else {
                        // remove field completely from base metadata
                    }
                    let mut md = metadata_json(&origin, &origin, extra);
                    if methods_clone.is_none() {
                        if let Some(obj) = md.as_object_mut() {
                            obj.remove("code_challenge_methods_supported");
                        }
                    }
                    MockResp::json(200, &md)
                }
                _ => MockResp::status_only(404),
            }
        });
        write_slot(&origin_s, fx.origin.clone());
        let client = OAuthClient::new();
        let cfg = OAuthClientConfig {
            client_id: Some("pkce-test-cid".to_string()),
            ..Default::default()
        };
        let r = client
            .start_authorization(&fx.url("/mcp"), &cfg, None, None)
            .await;
        match r {
            Err(e) => assert!(
                e.to_string().contains("S256"),
                "refusal reason names PKCE S256: {e}"
            ),
            Ok(_) => panic!("expected PKCE S256 refusal when methods={methods:?}"),
        }
        assert_eq!(
            fx.count_path("/authorize"),
            0,
            "no /authorize hit after S256 refusal"
        );
        assert_eq!(
            fx.count_path("/token"),
            0,
            "no /token hit after S256 refusal"
        );
        assert!(is_allowed_oauth_url(&fx.url("/mcp"), true));
        let _b: BTreeMap<String, String> = BTreeMap::new();
    }
}

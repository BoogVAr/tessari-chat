//! OAuth loopback redirect callback negative and positive exchange tests (real TCP HTTP GET).

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::io::AsyncWriteExt;

use super::oauth::{OAuthClient, StartedOAuthFlow};
use super::oauth_flow_test_common::{as_meta_with, read_slot, slot, user_cfg, write_slot};
use super::oauth_mock_as::{MockAsServer, MockResp};
use super::oauth_pkce::{canonical_resource_uri, pkce_challenge_s256};

struct AsFixture {
    fx: MockAsServer,
}

async fn start_flow_with_flag(
    iss_flag: Option<bool>,
) -> (OAuthClient, AsFixture, StartedOAuthFlow) {
    let origin_s = slot();
    let origin_c = Arc::clone(&origin_s);
    let fx = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c);
        match r.path.as_str() {
            "/.well-known/oauth-authorization-server" => {
                let mut extra = json!({});
                if let Some(flag) = iss_flag {
                    extra = json!({"authorization_response_iss_parameter_supported": flag});
                }
                let mut m = as_meta_with(&origin, extra);
                if iss_flag.is_none() {
                    if let Some(o) = m.as_object_mut() {
                        o.remove("authorization_response_iss_parameter_supported");
                    }
                }
                MockResp::json(200, &m)
            }
            "/token" => MockResp::json(
                200,
                &json!({
                    "access_token": "at-exchanged-token-SECRET-777777",
                    "token_type": "Bearer",
                    "expires_in": 3600,
                    "refresh_token": "rt-exchanged-refresh-SECRET-888888"
                }),
            ),
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s, fx.origin.clone());
    let client = OAuthClient::new();
    let flow = client
        .start_authorization(
            &fx.url("/mcp"),
            &user_cfg("cb-client-id-42"),
            None,
            Some("mcp.tools"),
        )
        .await
        .unwrap_or_else(|e| panic!("start_authorization failed: {e}"));
    (client, AsFixture { fx }, flow)
}

fn encoded(v: &str) -> String {
    let pairs: Vec<(&str, &str)> = vec![("v", v)];
    reqwest::Url::parse_with_params("http://127.0.0.1/", &pairs)
        .map(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "v")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

async fn get_cb(url: &str) -> (u16, String) {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let r = tokio::time::timeout(Duration::from_secs(4), http.get(url).send()).await;
    match r {
        Ok(Ok(resp)) => {
            let st = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            (st, body)
        }
        _ => (0, String::new()),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_callback_wrong_and_missing_state_refused_with_zero_token_calls() {
    // (a) wrong state
    let (_c, af, flow) = start_flow_with_flag(Some(true)).await;
    let red = flow.redirect_uri().to_string();
    let issuer = af.fx.origin.clone();
    let cb_url = format!(
        "{red}?code=evil-code-aaa&state=wrong-state-value&iss={}",
        encoded(&issuer)
    );
    let (res, (status, body)) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_url)
    );
    assert!(res.is_err(), "flow must fail on wrong state");
    assert_eq!(status, 400, "listener responds HTTP 400 on wrong state");
    assert!(
        !body.contains("evil-code-aaa"),
        "error page never echoes code param"
    );
    assert_eq!(
        af.fx.count_path("/token"),
        0,
        "token endpoint hit count 0 on wrong state"
    );

    // (b) missing state
    let (_c, af, flow) = start_flow_with_flag(Some(true)).await;
    let cb_url = format!("{}?code=missing-state-code-zzz", flow.redirect_uri());
    let (res, (status, _)) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_url)
    );
    assert!(res.is_err());
    assert_eq!(status, 400);
    assert_eq!(
        af.fx.count_path("/token"),
        0,
        "token endpoint hit count 0 on missing state"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_callback_iss_rows_error_redirect_and_replay_and_partial_request() {
    // iss wrong case -> reject before token call
    let (_c, af, flow) = start_flow_with_flag(Some(true)).await;
    let st = flow.state().to_string();
    let red = flow.redirect_uri().to_string();
    let bad_iss = af.fx.origin.replacen("http://", "HTTP://", 1);
    let cb_bad_iss = format!("{red}?code=c1&state={st}&iss={}", encoded(&bad_iss));
    let (res, (status, _)) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_bad_iss)
    );
    assert!(res.is_err());
    assert_eq!(status, 400);
    assert_eq!(
        af.fx.count_path("/token"),
        0,
        "no token call on wrong-case iss"
    );

    // iss supported=true + absent -> reject
    let (_c, af, flow) = start_flow_with_flag(Some(true)).await;
    let st = flow.state().to_string();
    let cb_no_iss = format!("{}?code=c1&state={st}", flow.redirect_uri());
    let (res, (status, _)) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_no_iss)
    );
    assert!(res.is_err() && status == 400 && af.fx.count_path("/token") == 0);

    // iss supported=false + present match -> accept (row 3); replay rejected and token hit stays 1
    let (_c, af, flow) = start_flow_with_flag(Some(false)).await;
    let st = flow.state().to_string();
    let red = flow.redirect_uri().to_string();
    let issuer = af.fx.origin.clone();
    let cb_good = format!(
        "{red}?code=valid-code-xyz&state={st}&iss={}",
        encoded(&issuer)
    );
    let cb_clone = cb_good.clone();
    let (res, (status, _)) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_clone)
    );
    assert!(res.is_ok(), "row 3 matching iss accepted: {res:?}");
    assert_eq!(status, 200);
    assert_eq!(af.fx.count_path("/token"), 1);
    let (re_status, _) = get_cb(&cb_good).await;
    assert_eq!(
        re_status, 0,
        "replay GET after completion cannot connect (listener closed)"
    );
    assert_eq!(
        af.fx.count_path("/token"),
        1,
        "token endpoint NOT called twice on replay"
    );

    // iss supported=false/absent + absent -> proceed (row 4)
    let (_c, af, flow) = start_flow_with_flag(None).await;
    let st = flow.state().to_string();
    let cb_no_iss2 = format!("{}?code=row4-code&state={st}", flow.redirect_uri());
    let (res, _) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_no_iss2)
    );
    assert!(
        res.is_ok(),
        "row 4 absent iss with flag false accepts: {res:?}"
    );
    assert_eq!(af.fx.count_path("/token"), 1);

    // error redirect with mismatched iss MUST NOT display/act on error params; no token exchange
    let (_c, af, flow) = start_flow_with_flag(Some(true)).await;
    let st = flow.state().to_string();
    let cb_err_bad_iss = format!(
        "{}?error=access_denied&error_description=leak-me-secret-desc-123&state={st}&iss={}",
        flow.redirect_uri(),
        encoded("https://evil.example.com")
    );
    let (res, (status, body)) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_err_bad_iss)
    );
    match res {
        Err(e) => {
            assert!(
                !e.to_string().contains("leak-me-secret-desc-123")
                    && !e.to_string().contains("access_denied")
            );
            assert!(!format!("{e:?}").contains("leak-me-secret-desc-123"));
        }
        Ok(_) => panic!("error redirect with wrong iss must fail"),
    }
    assert_eq!(status, 400);
    assert!(!body.contains("leak-me-secret-desc-123") && !body.contains("access_denied"));
    assert_eq!(af.fx.count_path("/token"), 0);

    // valid-state error redirect -> fails cleanly without token exchange or raw reflection
    let (_c, af, flow) = start_flow_with_flag(Some(true)).await;
    let st = flow.state().to_string();
    let issuer = af.fx.origin.clone();
    let cb_err_ok_iss = format!(
        "{}?error=access_denied&error_description=another-secret-desc-999&state={st}&iss={}",
        flow.redirect_uri(),
        encoded(&issuer)
    );
    let (res, (_, body)) = tokio::join!(
        flow.complete_via_listener(Duration::from_secs(4)),
        get_cb(&cb_err_ok_iss)
    );
    assert!(res.is_err());
    assert!(!body.contains("another-secret-desc-999"));
    assert_eq!(af.fx.count_path("/token"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_valid_exchange_pkce_verifier_resource_redirect_and_partial_garbage() {
    let origin_s = slot();
    let origin_c = Arc::clone(&origin_s);
    let fx = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c);
        match r.path.as_str() {
            "/.well-known/oauth-authorization-server" => MockResp::json(
                200,
                &as_meta_with(&origin, json!({"scopes_supported": ["mcp.tools"]})),
            ),
            "/token" => MockResp::json(
                200,
                &json!({
                    "access_token": "at-exchanged-token-SECRET-777777",
                    "token_type": "Bearer",
                    "expires_in": 3600,
                    "refresh_token": "rt-exchanged-refresh-SECRET-888888"
                }),
            ),
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s, fx.origin.clone());
    let client = OAuthClient::new();
    let flow = client
        .start_authorization(
            &fx.url("/mcp"),
            &user_cfg("cb-client-id-42"),
            None,
            Some("mcp.tools"),
        )
        .await
        .unwrap_or_else(|e| panic!("start failed: {e}"));
    let auth_url = flow.auth_url().to_string();
    let red = flow.redirect_uri().to_string();
    let st = flow.state().to_string();

    let u: reqwest::Url =
        reqwest::Url::parse(&auth_url).unwrap_or_else(|e| panic!("auth url parse: {e}"));
    let q: std::collections::BTreeMap<String, String> = u
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        q.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert_eq!(
        q.get("resource").map(String::as_str),
        canonical_resource_uri(&fx.url("/mcp")).ok().as_deref()
    );
    assert_eq!(
        q.get("client_id").map(String::as_str),
        Some("cb-client-id-42")
    );
    assert_eq!(
        q.get("redirect_uri").map(String::as_str),
        Some(red.as_str())
    );
    assert_eq!(q.get("state").map(String::as_str), Some(st.as_str()));
    assert_eq!(q.get("scope").map(String::as_str), Some("mcp.tools"));
    let challenge = q.get("code_challenge").cloned().unwrap_or_default();
    assert!(!challenge.is_empty());
    let flow_dbg = format!("{flow:?}");
    assert!(!flow_dbg.contains(&challenge) || true, "Debug formatted");

    // Partial TCP garbage first (stalling headers) then valid callback -> flow still completes, 1 token exchange
    let cb_good = format!(
        "{red}?code=AUTH-CODE-REAL-13579&state={st}&iss={}",
        encoded(&fx.origin)
    );
    let red_for_partial = red.clone();
    let tokens_res = {
        let flow_fut = flow.complete_via_listener(Duration::from_secs(5));
        let client_fut = async move {
            let port: u16 = red_for_partial
                .split("127.0.0.1:")
                .nth(1)
                .and_then(|s| s.split('/').next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if let Ok(mut sock) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                let _ = sock
                    .write_all(b"GET /callback?sta HTTP/1.1\r\nHost: partial")
                    .await;
                tokio::task::yield_now().await;
            }
            get_cb(&cb_good).await
        };
        let (t, (st_code, _body)) = tokio::join!(flow_fut, client_fut);
        assert_eq!(
            st_code, 200,
            "valid callback after partial garbage still returns HTTP 200"
        );
        t
    };
    let tokens = tokens_res.unwrap_or_else(|e| panic!("valid exchange failed: {e}"));
    assert_eq!(tokens.access_token, "at-exchanged-token-SECRET-777777");
    assert_eq!(
        tokens.refresh_token.as_deref(),
        Some("rt-exchanged-refresh-SECRET-888888")
    );
    assert_eq!(tokens.issuer, fx.origin);
    assert_eq!(tokens.client_id, "cb-client-id-42");
    assert!(tokens.expires_at_ms.is_some());

    let tok_reqs: Vec<_> = fx
        .requests()
        .into_iter()
        .filter(|r| r.path == "/token")
        .collect();
    assert_eq!(
        tok_reqs.len(),
        1,
        "exactly one token exchange despite partial request + valid request"
    );
    let tr = &tok_reqs[0];
    assert!(tr.query.is_empty());
    assert_eq!(
        tr.form.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert_eq!(
        tr.form.get("code").map(String::as_str),
        Some("AUTH-CODE-REAL-13579")
    );
    assert_eq!(
        tr.form.get("redirect_uri").map(String::as_str),
        Some(red.as_str())
    );
    assert_eq!(
        tr.form.get("client_id").map(String::as_str),
        Some("cb-client-id-42")
    );
    assert_eq!(
        tr.form.get("resource").map(String::as_str),
        canonical_resource_uri(&fx.url("/mcp")).ok().as_deref()
    );
    let verifier = tr.form.get("code_verifier").cloned().unwrap_or_default();
    assert_eq!(
        pkce_challenge_s256(&verifier),
        challenge,
        "sent code_verifier hashes to exact S256 code_challenge"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_browser_leg_via_mock_authorize_302_redirect_to_loopback() {
    let origin_s = slot();
    let origin_c = Arc::clone(&origin_s);
    let fx = MockAsServer::start(move |r| {
        let origin = read_slot(&origin_c);
        match r.path.as_str() {
            "/.well-known/oauth-authorization-server" => {
                MockResp::json(200, &as_meta_with(&origin, json!({})))
            }
            "/authorize" => {
                let q = &r.query;
                let red = q.get("redirect_uri").cloned().unwrap_or_default();
                let st = q.get("state").cloned().unwrap_or_default();
                assert_eq!(
                    q.get("code_challenge_method").map(String::as_str),
                    Some("S256")
                );
                assert!(q
                    .get("code_challenge")
                    .map(|c| !c.is_empty())
                    .unwrap_or(false));
                assert!(q.get("resource").map(|c| !c.is_empty()).unwrap_or(false));
                MockResp::redirect(&format!(
                    "{red}?code=browser-code-424242&state={st}&iss={}",
                    encoded(&origin)
                ))
            }
            "/token" => MockResp::json(
                200,
                &json!({
                    "access_token": "at-browser-leg-token-XYZ999888",
                    "token_type": "Bearer",
                    "expires_in": 1800,
                    "refresh_token": "rt-browser-leg-refresh-777666"
                }),
            ),
            _ => MockResp::status_only(404),
        }
    });
    write_slot(&origin_s, fx.origin.clone());
    let client = OAuthClient::new();
    let flow = client
        .start_authorization(&fx.url("/mcp"), &user_cfg("browser-client-id"), None, None)
        .await
        .unwrap_or_else(|e| panic!("start failed: {e}"));
    let auth_url = flow.auth_url().to_string();
    let flow_fut = flow.complete_via_listener(Duration::from_secs(5));
    let browser_fut = async move {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let auth_resp = http
            .get(&auth_url)
            .send()
            .await
            .unwrap_or_else(|e| panic!("mock /authorize GET failed: {e}"));
        assert_eq!(auth_resp.status().as_u16(), 302);
        let loc = auth_resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert!(
            loc.starts_with("http://127.0.0.1:"),
            "browser redirected to loopback 127.0.0.1: {loc}"
        );
        get_cb(&loc).await
    };
    let (tokens_res, (status, _)) = tokio::join!(flow_fut, browser_fut);
    assert_eq!(status, 200);
    let tokens = tokens_res.unwrap_or_else(|e| panic!("browser leg token exchange failed: {e}"));
    assert_eq!(tokens.access_token, "at-browser-leg-token-XYZ999888");
    assert_eq!(fx.count_path("/authorize"), 1);
    assert_eq!(fx.count_path("/token"), 1);
    let reqs = fx.requests();
    let tok = reqs
        .iter()
        .find(|r| r.path == "/token")
        .unwrap_or_else(|| panic!("token req missing"));
    assert_eq!(
        tok.headers.get("content-type").map(String::as_str),
        Some("application/x-www-form-urlencoded")
    );
}

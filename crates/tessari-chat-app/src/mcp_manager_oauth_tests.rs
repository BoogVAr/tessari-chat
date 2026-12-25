//! `McpManager` OAuth sign-in E2E, token storage secrecy, refresh rotation and resource-binding tests.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tessari_chat_infrastructure::mcp::oauth_pkce::{canonical_resource_uri, pkce_challenge_s256};
use tessari_chat_infrastructure::mcp::stdio::StdioTimeouts;
use tessari_chat_storage::Storage;
use tessari_chat_types::{McpAuthMode, McpOAuthTokens, McpServerDraft, McpTransport};

use crate::mcp_manager::{McpHealthState, McpManager};
use crate::mcp_manager_fixtures::wait_until;
use crate::mcp_manager_http_fixture::{raw_http, LHttpReq, LHttpResp, LoopbackHttp};

struct OAuthMockState {
    valid_access: Vec<String>,
    refresh_calls: usize,
    force_invalid_grant: bool,
    omit_refresh_on_rotation: bool,
    current_rt: String,
    next_seq: usize,
    codes: BTreeMap<String, (String, String, String)>,
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(*b));
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

struct OAuthEnv {
    fx: LoopbackHttp,
    state: Arc<StdMutex<OAuthMockState>>,
}

impl OAuthEnv {
    fn start() -> Self {
        let state = Arc::new(StdMutex::new(OAuthMockState {
            valid_access: Vec::new(),
            refresh_calls: 0,
            force_invalid_grant: false,
            omit_refresh_on_rotation: false,
            current_rt: String::new(),
            next_seq: 1,
            codes: BTreeMap::new(),
        }));
        let state_c = Arc::clone(&state);
        let fx = LoopbackHttp::start(move |r: &LHttpReq| handle_req(&state_c, r));
        // Pre-seed origin via Host header computed per request in handle_req (reliable 127.0.0.1:<port>)
        Self { fx, state }
    }
}

fn handle_req(state: &Arc<StdMutex<OAuthMockState>>, r: &LHttpReq) -> LHttpResp {
    let host = r.headers.get("host").cloned().unwrap_or_default();
    let origin = format!("http://{host}");
    let mcp_canonical = canonical_resource_uri(&format!("{origin}/mcp")).unwrap_or_default();
    match r.path.as_str() {
        "/mcp" => {
            let auth = r
                .headers
                .get("authorization")
                .map(String::as_str)
                .unwrap_or("");
            let tok = auth.strip_prefix("Bearer ").unwrap_or("");
            let ok = match state.lock() {
                Ok(g) => g.valid_access.iter().any(|t| t == tok),
                Err(e) => e.into_inner().valid_access.iter().any(|t| t == tok),
            };
            if !ok {
                return LHttpResp::Raw {
                    status: 401,
                    headers: vec![("WWW-Authenticate".to_string(), format!("Bearer realm=\"mcp\", resource_metadata=\"{origin}/.well-known/custom-prm\""))],
                    body: b"unauthorized".to_vec(),
                };
            }
            let method = r.json.get("method").and_then(Value::as_str).unwrap_or("");
            let id = r.json.get("id").and_then(Value::as_u64).unwrap_or(0);
            match method {
                "server/discover" => LHttpResp::json(
                    200,
                    &json!({"jsonrpc":"2.0","id":id,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}}),
                ),
                "tools/list" => LHttpResp::json(
                    200,
                    &json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"x","inputSchema":{"type":"object"}},{"name":"y","inputSchema":{"type":"object"}},{"name":"z","inputSchema":{"type":"object"}}]}}),
                ),
                "tools/call" => LHttpResp::json(
                    200,
                    &json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"protected-ok"}]}}),
                ),
                _ => LHttpResp::json(200, &json!({"jsonrpc":"2.0","id":id,"result":{}})),
            }
        }
        "/.well-known/custom-prm" => LHttpResp::json(
            200,
            &json!({
                "resource": mcp_canonical,
                "authorization_servers": [format!("{origin}/tenant1")]
            }),
        ),
        "/.well-known/oauth-authorization-server/tenant1" => LHttpResp::status_only(404),
        "/.well-known/openid-configuration/tenant1" => LHttpResp::status_only(404),
        "/tenant1/.well-known/openid-configuration" => {
            let issuer = format!("{origin}/tenant1");
            LHttpResp::json(
                200,
                &json!({
                    "issuer": issuer,
                    "authorization_endpoint": format!("{origin}/authorize"),
                    "token_endpoint": format!("{origin}/token"),
                    "registration_endpoint": format!("{origin}/register"),
                    "code_challenge_methods_supported": ["S256"],
                    "authorization_response_iss_parameter_supported": true,
                    "client_id_metadata_document_supported": false
                }),
            )
        }
        "/register" => LHttpResp::json(201, &json!({"client_id": "mgr-dcr-client-001"})),
        "/authorize" => {
            let red = r.query.get("redirect_uri").cloned().unwrap_or_default();
            let st = r.query.get("state").cloned().unwrap_or_default();
            let ch = r.query.get("code_challenge").cloned().unwrap_or_default();
            let cid = r.query.get("client_id").cloned().unwrap_or_default();
            let res = r.query.get("resource").cloned().unwrap_or_default();
            if res != mcp_canonical || ch.is_empty() || red.is_empty() {
                return LHttpResp::status_only(400);
            }
            let seq = state
                .lock()
                .map(|g| g.codes.len() + g.next_seq * 100)
                .unwrap_or(1);
            let code = format!("mgr-code-{seq}-unique");
            if let Ok(mut g) = state.lock() {
                g.codes.insert(code.clone(), (ch, red.clone(), cid));
            }
            let loc = format!(
                "{red}?code={}&state={}&iss={}",
                percent_encode(&code),
                percent_encode(&st),
                percent_encode(&format!("{origin}/tenant1"))
            );
            LHttpResp::redirect(&loc)
        }
        "/token" => {
            let mut g = match state.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            let grant = r.form.get("grant_type").map(String::as_str).unwrap_or("");
            if grant == "authorization_code" {
                let code = r.form.get("code").cloned().unwrap_or_default();
                let Some((ch, red, cid)) = g.codes.remove(&code) else {
                    return LHttpResp::json(400, &json!({"error": "invalid_grant"}));
                };
                let v = r.form.get("code_verifier").cloned().unwrap_or_default();
                if pkce_challenge_s256(&v) != ch
                    || r.form.get("redirect_uri") != Some(&red)
                    || r.form.get("client_id") != Some(&cid)
                    || r.form.get("resource").map(String::as_str) != Some(mcp_canonical.as_str())
                {
                    return LHttpResp::json(400, &json!({"error": "invalid_grant"}));
                }
                let n = g.next_seq;
                g.next_seq += 1;
                let at = format!("mgr-at-secret-{n}-aaaaaaaaaaaa");
                let rt = format!("mgr-rt-secret-{n}-bbbbbbbbbbbb");
                g.valid_access = vec![at.clone()];
                g.current_rt = rt.clone();
                return LHttpResp::json(
                    200,
                    &json!({"access_token": at, "refresh_token": rt, "token_type": "Bearer", "expires_in": 3600}),
                );
            }
            if grant == "refresh_token" {
                g.refresh_calls += 1;
                if g.force_invalid_grant {
                    return LHttpResp::json(400, &json!({"error": "invalid_grant"}));
                }
                let rt_in = r.form.get("refresh_token").cloned().unwrap_or_default();
                if rt_in != g.current_rt {
                    return LHttpResp::json(400, &json!({"error": "invalid_grant"}));
                }
                let n = g.next_seq;
                g.next_seq += 1;
                let at = format!("mgr-at-refreshed-{n}-cccccccccccc");
                g.valid_access = vec![at.clone()];
                if g.omit_refresh_on_rotation {
                    return LHttpResp::json(
                        200,
                        &json!({"access_token": at, "token_type": "Bearer", "expires_in": 120}),
                    );
                }
                let new_rt = format!("mgr-rt-rotated-{n}-dddddddddddd");
                g.current_rt = new_rt.clone();
                return LHttpResp::json(
                    200,
                    &json!({"access_token": at, "refresh_token": new_rt, "token_type": "Bearer", "expires_in": 120}),
                );
            }
            LHttpResp::json(400, &json!({"error": "unsupported_grant_type"}))
        }
        _ => LHttpResp::status_only(404),
    }
}

async fn fake_browser_flow(auth_url: &str, status_out: &Arc<StdMutex<u16>>) {
    let (st, hdrs, _) = raw_http("GET", auth_url, &[], "", Duration::from_secs(4)).await;
    if st != 302 {
        if let Ok(mut g) = status_out.lock() {
            *g = st;
        }
        return;
    }
    let loc = hdrs.get("location").cloned().unwrap_or_default();
    let (cb_st, _, _) = raw_http("GET", &loc, &[], "", Duration::from_secs(4)).await;
    if let Ok(mut g) = status_out.lock() {
        *g = cb_st;
    }
}

fn mgr_timeouts() -> StdioTimeouts {
    StdioTimeouts {
        probe: Duration::from_secs(2),
        init: Duration::from_secs(2),
        list: Duration::from_secs(2),
        call: Duration::from_secs(3),
        close_grace: Duration::from_millis(100),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_sign_in_e2e_persists_tokens_refreshes_rotates_and_invalid_grant_needs_auth() {
    let env = OAuthEnv::start();
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage failed: {e}"));
    let servers = storage.mcp_servers();
    let mgr = McpManager::new(servers.clone()).with_timeouts(mgr_timeouts());

    let draft = McpServerDraft {
        name: "remote-oauth".to_string(),
        transport: McpTransport::Http,
        url: Some(env.fx.url("/mcp")),
        auth_mode: McpAuthMode::OAuth,
        enabled: true,
        protocol: "auto".to_string(),
        ..Default::default()
    };
    let view = servers
        .create(draft)
        .await
        .unwrap_or_else(|e| panic!("create failed: {e}"));

    // Initial healthcheck -> 401 -> NeedsAuth
    let h0 = mgr
        .healthcheck(&view.id)
        .await
        .unwrap_or_else(|e| panic!("initial healthcheck err: {e}"));
    assert_eq!(h0.state, McpHealthState::NeedsAuth);

    // sign_in_oauth with injected browser opener (never launches OS browser)
    let op_calls = Arc::new(AtomicUsize::new(0));
    let op_c = Arc::clone(&op_calls);
    let cb_status = Arc::new(StdMutex::new(0_u16));
    let cb_c = Arc::clone(&cb_status);
    let h1 = mgr
        .sign_in_oauth(&view.id, move |url| {
            op_c.fetch_add(1, Ordering::SeqCst);
            let u = url.to_string();
            let sc = Arc::clone(&cb_c);
            tokio::spawn(async move {
                fake_browser_flow(&u, &sc).await;
            });
        })
        .await
        .unwrap_or_else(|e| panic!("sign_in_oauth failed: {e}"));
    assert_eq!(op_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        h1.state,
        McpHealthState::Connected,
        "sign-in connects OAuth server: {h1:?}"
    );
    assert_eq!(h1.tool_count, 3);
    wait_until("callback HTTP 200 observed", || {
        cb_status.lock().map(|g| *g == 200).unwrap_or(false)
    })
    .await;

    let tokens = servers
        .get_oauth_tokens(&view.id)
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| panic!("tokens persisted after sign-in"));
    assert_eq!(tokens.issuer, format!("{}/tenant1", env.fx.origin));
    assert_eq!(tokens.client_id, "mgr-dcr-client-001");
    assert_eq!(
        tokens.resource,
        canonical_resource_uri(&env.fx.url("/mcp")).unwrap_or_default()
    );
    assert_eq!(env.fx.count_path("/register"), 1, "DCR performed once");

    // Tokens never on McpServerView JSON
    let v_after = servers
        .get(&view.id)
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| panic!("view missing"));
    let vj = serde_json::to_string(&v_after).unwrap_or_default();
    assert!(v_after.has_oauth_tokens);
    assert!(
        !vj.contains(&tokens.access_token)
            && !vj.contains(tokens.refresh_token.as_deref().unwrap_or("___"))
    );

    // Resource saw Bearer token ONLY in Authorization header, never query string
    assert!(env
        .fx
        .snapshot()
        .iter()
        .filter(|r| r.path == "/token")
        .all(|r| r.method == "POST" && r.raw_body.contains("grant_type=")));
    for r in env.fx.snapshot().iter().filter(|r| r.path == "/mcp") {
        assert!(r.query.is_empty(), "MCP endpoint query carries no tokens");
        for v in r.query.values() {
            assert!(!v.contains("mgr-at-"));
        }
    }

    // Simulate expired access token -> next healthcheck refreshes once and rotates refresh token
    let old_rt = tokens.refresh_token.clone().unwrap_or_default();
    if let Ok(mut g) = env.state.lock() {
        g.valid_access.clear();
    }
    let h2 = mgr
        .healthcheck(&view.id)
        .await
        .unwrap_or_else(|e| panic!("post-expiry healthcheck failed: {e}"));
    assert_eq!(
        h2.state,
        McpHealthState::Connected,
        "401 triggered single refresh + reconnect"
    );
    let t2 = servers
        .get_oauth_tokens(&view.id)
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| panic!("tokens after refresh"));
    assert_ne!(t2.access_token, tokens.access_token);
    assert_ne!(
        t2.refresh_token.as_deref().unwrap_or(""),
        old_rt.as_str(),
        "refresh token rotated in DB"
    );
    assert_eq!(
        env.state.lock().map(|g| g.refresh_calls).unwrap_or(0),
        1,
        "exactly 1 refresh call"
    );

    // Next expiry with AS omitting refresh_token -> keeps prior refresh token
    if let Ok(mut g) = env.state.lock() {
        g.valid_access.clear();
        g.omit_refresh_on_rotation = true;
    }
    let h3 = mgr
        .healthcheck(&view.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck 3 failed: {e}"));
    assert_eq!(h3.state, McpHealthState::Connected);
    let t3 = servers
        .get_oauth_tokens(&view.id)
        .await
        .unwrap_or(None)
        .unwrap_or_else(|| panic!("t3"));
    assert_eq!(
        t3.refresh_token.as_deref(),
        t2.refresh_token.as_deref(),
        "prior refresh token kept when omitted"
    );
    assert_eq!(env.state.lock().map(|g| g.refresh_calls).unwrap_or(0), 2);

    // invalid_grant on refresh -> NO retry loop, health NeedsAuth, tokens not in detail
    let rt_before_err = t3.refresh_token.clone().unwrap_or_default();
    if let Ok(mut g) = env.state.lock() {
        g.valid_access.clear();
        g.omit_refresh_on_rotation = false;
        g.force_invalid_grant = true;
    }
    let h4 = mgr
        .healthcheck(&view.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck 4 failed: {e}"));
    assert_eq!(h4.state, McpHealthState::NeedsAuth);
    assert!(!h4.detail.contains(&rt_before_err) && !h4.detail.contains(&t3.access_token));
    assert_eq!(
        env.state.lock().map(|g| g.refresh_calls).unwrap_or(0),
        3,
        "invalid_grant caused NO extra retries (1 hit for this attempt)"
    );
    mgr.shutdown().await.ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_stored_tokens_not_sent_when_server_resource_or_issuer_changed() {
    let env = OAuthEnv::start();
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage failed: {e}"));
    let servers = storage.mcp_servers();
    let mgr = McpManager::new(servers.clone()).with_timeouts(mgr_timeouts());

    let draft = McpServerDraft {
        name: "changed-resource".to_string(),
        transport: McpTransport::Http,
        url: Some(env.fx.url("/mcp")),
        auth_mode: McpAuthMode::OAuth,
        enabled: true,
        ..Default::default()
    };
    let view = servers
        .create(draft)
        .await
        .unwrap_or_else(|e| panic!("create failed: {e}"));
    // Stored tokens bound to a DIFFERENT resource/issuer (e.g. previous URL before user edited config)
    servers
        .set_oauth_tokens(
            &view.id,
            Some(McpOAuthTokens {
                access_token: "at-old-bound-secret-do-not-send-111".to_string(),
                refresh_token: Some("rt-old-bound-secret-do-not-send-222".to_string()),
                expires_at_ms: None,
                resource: "http://127.0.0.1:1/old-mcp".to_string(),
                issuer: "http://127.0.0.1:1/old-issuer".to_string(),
                client_id: "old-client".to_string(),
            }),
        )
        .await
        .unwrap_or_else(|e| panic!("seed tokens failed: {e}"));

    let h = mgr
        .healthcheck(&view.id)
        .await
        .unwrap_or_else(|e| panic!("healthcheck failed: {e}"));
    assert_eq!(h.state, McpHealthState::NeedsAuth);
    for r in env.fx.snapshot().iter() {
        let auth = r
            .headers
            .get("authorization")
            .map(String::as_str)
            .unwrap_or("");
        assert!(
            !auth.contains("at-old-bound-secret-do-not-send-111"),
            "old resource-bound access token NEVER sent to changed URL"
        );
        assert!(
            r.form.get("refresh_token").map(String::as_str)
                != Some("rt-old-bound-secret-do-not-send-222"),
            "old refresh token NEVER sent to different resource/issuer"
        );
    }
    assert_eq!(
        env.fx.count_path("/token"),
        0,
        "no refresh attempted against wrong issuer"
    );
    mgr.shutdown().await.ok();
}

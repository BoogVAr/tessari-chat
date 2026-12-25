//! Shared mock AS metadata builders for OAuth flow tests.

use std::sync::{Arc, Mutex as StdMutex};

use serde_json::{json, Value};
use tessari_chat_types::{McpOAuthTokens, OAuthClientConfig};

pub(super) fn slot() -> Arc<StdMutex<String>> {
    Arc::new(StdMutex::new(String::new()))
}

pub(super) fn read_slot(s: &Arc<StdMutex<String>>) -> String {
    match s.lock() {
        Ok(g) => g.clone(),
        Err(e) => e.into_inner().clone(),
    }
}

pub(super) fn write_slot(s: &Arc<StdMutex<String>>, v: String) {
    if let Ok(mut g) = s.lock() {
        *g = v;
    }
}

pub(super) fn as_meta_with(origin: &str, extra: Value) -> Value {
    let mut m = json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/token"),
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true
    });
    if let (Some(obj), Some(ex)) = (m.as_object_mut(), extra.as_object()) {
        for (k, v) in ex {
            obj.insert(k.clone(), v.clone());
        }
    }
    m
}

pub(super) fn user_cfg(client_id: &str) -> OAuthClientConfig {
    OAuthClientConfig {
        client_id: Some(client_id.to_string()),
        ..Default::default()
    }
}

pub(super) fn sample_tokens(issuer: &str) -> McpOAuthTokens {
    McpOAuthTokens {
        access_token: "at-initial-secret-999999111".to_string(),
        refresh_token: Some("rt-initial-secret-999999222".to_string()),
        expires_at_ms: None,
        resource: "http://127.0.0.1:1/mcp".to_string(),
        issuer: issuer.to_string(),
        client_id: "client-bind-id-1".to_string(),
    }
}

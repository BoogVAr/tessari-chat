//! OAuth 2.1 relying-party client for MCP servers (PKCE S256, loopback redirect, refresh).

pub use super::oauth_flow::StartedOAuthFlow;
pub use super::oauth_types::{
    choose_client_registration, is_allowed_oauth_url, pkce_s256_supported, validate_iss_response,
    ClientRegistrationChoice, DiscoveredAuth, ProtectedResourceMetadata,
};

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};

#[derive(Clone)]
pub(crate) struct CachedDcrClient {
    pub client_id: String,
    pub client_secret: Option<String>,
}

pub(crate) struct OAuthClientInner {
    pub http: reqwest::Client,
    pub allow_loopback_http: bool,
    pub client_name: String,
    // bgv-allow(shared-map-lock): sync-only DCR client_id cache lookup/insert, never across .await
    pub dcr_cache: StdMutex<HashMap<String, CachedDcrClient>>,
    // Dedicated single-flight refresh lock (never used for any other purpose).
    pub refresh_gate: tokio::sync::Mutex<()>,
}

/// OAuth 2.1 relying-party client (loopback HTTP allowed only on loopback hosts).
#[derive(Clone)]
pub struct OAuthClient {
    pub(crate) inner: Arc<OAuthClientInner>,
}

impl std::fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthClient")
            .field("allow_loopback_http", &self.inner.allow_loopback_http)
            .field("client_name", &self.inner.client_name)
            .finish()
    }
}

impl OAuthClient {
    /// Creates an OAuth client allowing loopback `http://127.0.0.1` URLs (non-loopback `http` always refused).
    pub fn new() -> Self {
        Self::with_loopback_http(true)
    }

    /// Creates an OAuth client with explicit loopback-HTTP allowance.
    pub fn with_loopback_http(allow_loopback_http: bool) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        Self {
            inner: Arc::new(OAuthClientInner {
                http,
                allow_loopback_http,
                client_name: "Tessari Chat".to_string(),
                dcr_cache: StdMutex::new(HashMap::new()),
                refresh_gate: tokio::sync::Mutex::new(()),
            }),
        }
    }
}

impl Default for OAuthClient {
    fn default() -> Self {
        Self::new()
    }
}

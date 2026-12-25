//! `OAuthClient` authorization start, DCR registration and token refresh methods.

use std::time::Duration;

use tessari_chat_types::{McpOAuthTokens, OAuthClientConfig};

use super::error::{McpError, McpResult};
use super::oauth::{is_allowed_oauth_url, CachedDcrClient, OAuthClient};
use super::oauth_flow::{parse_token_response, StartedOAuthFlow};
use super::oauth_pkce::{canonical_resource_uri, generate_pkce, generate_state};
use super::oauth_types::{
    choose_client_registration, ClientRegistrationChoice, DcrRequest, DcrResponse,
};
use super::stdio_io::redact_secrets;

const MAX_TOKEN_BODY_BYTES: usize = 2 * 1024 * 1024;

fn oauth_err(reason: &str) -> McpError {
    McpError::OAuth {
        reason: reason.to_string(),
    }
}

impl OAuthClient {
    pub async fn start_authorization(
        &self,
        server_url: &str,
        oauth_cfg: &OAuthClientConfig,
        resource_metadata_url: Option<&str>,
        scope_hint: Option<&str>,
    ) -> McpResult<StartedOAuthFlow> {
        // Discovery validates issuer and S256 BEFORE binding listener or building auth URL.
        let disc = self
            .discover(server_url, oauth_cfg, resource_metadata_url, scope_hint)
            .await?;

        let explicit_redirect = oauth_cfg
            .redirect_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let mut bind_port = oauth_cfg.callback_port.unwrap_or(0);
        if let Some(ru) = explicit_redirect.as_deref() {
            if !is_allowed_oauth_url(ru, self.inner.allow_loopback_http) {
                return Err(oauth_err("explicit redirect_uri URL scheme not allowed"));
            }
            if let Ok(u) = reqwest::Url::parse(ru) {
                if matches!(u.host_str(), Some("127.0.0.1" | "localhost")) {
                    if let Some(p) = u.port() {
                        bind_port = p;
                    }
                }
            }
        }
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", bind_port))
            .await
            .map_err(|_| McpError::Transport {
                reason: "failed to bind OAuth loopback 127.0.0.1 callback listener".to_string(),
            })?;
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let redirect_uri =
            explicit_redirect.unwrap_or_else(|| format!("http://127.0.0.1:{port}/callback"));

        let choice = choose_client_registration(
            oauth_cfg.client_id.as_deref(),
            oauth_cfg.client_metadata_url.as_deref(),
            disc.metadata
                .client_id_metadata_document_supported
                .unwrap_or(false),
            disc.metadata.registration_endpoint.as_deref(),
        );
        let (client_id, client_secret) = match choice {
            ClientRegistrationChoice::UserClientId => {
                let cid = oauth_cfg
                    .client_id
                    .clone()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                (cid, oauth_cfg.client_secret.clone())
            }
            ClientRegistrationChoice::Cimd { client_id_url } => (client_id_url, None),
            ClientRegistrationChoice::DynamicRegistration => {
                let cache_key = disc.issuer.clone();
                let cached = self
                    .inner
                    .dcr_cache
                    .lock()
                    .ok()
                    .and_then(|g| g.get(&cache_key).cloned());
                let entry = match cached {
                    Some(c) => c,
                    None => {
                        let reg_url = disc
                            .metadata
                            .registration_endpoint
                            .clone()
                            .ok_or_else(|| oauth_err("AS registration endpoint missing"))?;
                        self.register_dcr(
                            &reg_url,
                            &redirect_uri,
                            oauth_cfg.scope.as_deref().or(scope_hint),
                        )
                        .await?
                    }
                };
                if let Ok(mut g) = self.inner.dcr_cache.lock() {
                    g.entry(cache_key).or_insert_with(|| entry.clone());
                }
                (entry.client_id, entry.client_secret)
            }
            ClientRegistrationChoice::NeedsManualClientId => {
                return Err(oauth_err(
                    "client_id required: configure a manual OAuth client_id for this server",
                ));
            }
        };

        let pkce = generate_pkce();
        let state = generate_state();
        let scope = oauth_cfg
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                scope_hint
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .or_else(|| {
                disc.metadata
                    .scopes_supported
                    .as_ref()
                    .filter(|s| !s.is_empty())
                    .map(|s| s.join(" "))
            });

        let mut auth_url = reqwest::Url::parse(&disc.metadata.authorization_endpoint)
            .map_err(|_| oauth_err("invalid authorization endpoint URL"))?;
        {
            let mut qp = auth_url.query_pairs_mut();
            qp.append_pair("response_type", "code");
            qp.append_pair("client_id", &client_id);
            qp.append_pair("redirect_uri", &redirect_uri);
            qp.append_pair("code_challenge", &pkce.challenge);
            qp.append_pair("code_challenge_method", "S256");
            qp.append_pair("state", &state);
            qp.append_pair("resource", &disc.resource);
            if let Some(sc) = scope.as_deref() {
                qp.append_pair("scope", sc);
            }
        }

        Ok(StartedOAuthFlow {
            auth_url: auth_url.to_string(),
            redirect_uri,
            state,
            verifier: pkce.verifier,
            client_id,
            client_secret,
            token_endpoint: disc.metadata.token_endpoint.clone(),
            expected_issuer: disc.issuer.clone(),
            iss_supported: disc.metadata.authorization_response_iss_parameter_supported,
            resource: disc.resource,
            allow_loopback_http: self.inner.allow_loopback_http,
            http: self.inner.http.clone(),
            listener: Some(listener),
        })
    }

    async fn register_dcr(
        &self,
        registration_url: &str,
        redirect_uri: &str,
        scope: Option<&str>,
    ) -> McpResult<CachedDcrClient> {
        if !is_allowed_oauth_url(registration_url, self.inner.allow_loopback_http) {
            return Err(oauth_err("registration endpoint URL not allowed"));
        }
        let body = DcrRequest {
            client_name: &self.inner.client_name,
            redirect_uris: vec![redirect_uri.to_string()],
            grant_types: vec!["authorization_code", "refresh_token"],
            response_types: vec!["code"],
            application_type: "native",
            token_endpoint_auth_method: "none",
            scope,
        };
        let fut = async {
            self.inner
                .http
                .post(registration_url)
                .json(&body)
                .send()
                .await
                .map_err(|_| McpError::Transport {
                    reason: "dynamic client registration request failed".to_string(),
                })
        };
        let resp = tokio::time::timeout(Duration::from_secs(15), fut)
            .await
            .map_err(|_| McpError::Timeout {
                method: "dcr_register".to_string(),
                timeout_ms: 15_000,
            })??;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(oauth_err(&format!(
                "dynamic client registration failed (HTTP {status})"
            )));
        }
        let bytes = resp.bytes().await.map_err(|_| McpError::Transport {
            reason: "DCR response read failed".to_string(),
        })?;
        if bytes.len() > MAX_TOKEN_BODY_BYTES {
            return Err(McpError::FrameTooLarge {
                size: bytes.len(),
                limit: MAX_TOKEN_BODY_BYTES,
            });
        }
        let dcr: DcrResponse =
            serde_json::from_slice(&bytes).map_err(|_| oauth_err("DCR response invalid JSON"))?;
        if dcr.client_id.trim().is_empty() {
            return Err(oauth_err("DCR response missing client_id"));
        }
        Ok(CachedDcrClient {
            client_id: dcr.client_id,
            client_secret: dcr.client_secret,
        })
    }

    /// Refreshes OAuth access token via token endpoint with single-flight serialization and rotation.
    pub async fn refresh_tokens(
        &self,
        current: &McpOAuthTokens,
        server_url: &str,
        oauth_cfg: &OAuthClientConfig,
    ) -> McpResult<McpOAuthTokens> {
        let _single_flight = self.inner.refresh_gate.lock().await;
        let refresh_token = current
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| oauth_err("no refresh token stored for server"))?;
        if !is_allowed_oauth_url(&current.issuer, self.inner.allow_loopback_http) {
            return Err(oauth_err("stored OAuth issuer URL scheme not allowed"));
        }
        let md = self.fetch_as_metadata_for_issuer(&current.issuer).await?;
        let resource = canonical_resource_uri(server_url)?;
        if !current.resource.is_empty() && current.resource != resource {
            return Err(oauth_err(
                "stored OAuth refresh token resource does not match server URL",
            ));
        }

        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", current.client_id.as_str()),
            ("resource", resource.as_str()),
        ];
        if let Some(cs) = oauth_cfg.client_secret.as_deref().filter(|s| !s.is_empty()) {
            form.push(("client_secret", cs));
        }
        let fut = async {
            self.inner
                .http
                .post(&md.token_endpoint)
                .form(&form)
                .send()
                .await
                .map_err(|_| McpError::Transport {
                    reason: "refresh token HTTP request failed".to_string(),
                })
        };
        let resp = tokio::time::timeout(Duration::from_secs(15), fut)
            .await
            .map_err(|_| McpError::Timeout {
                method: "token_refresh".to_string(),
                timeout_ms: 15_000,
            })??;
        parse_token_response(
            resp,
            current.refresh_token.clone(),
            &resource,
            &current.issuer,
            &current.client_id,
            &[],
            true,
        )
        .await
        .map_err(|e| {
            // Never surface raw secret strings inside OAuth error reasons.
            let safe = redact_secrets(
                &e.to_string(),
                &[refresh_token.to_string(), current.access_token.clone()],
            );
            match e {
                McpError::OAuth { .. } => e,
                _ => McpError::OAuth { reason: safe },
            }
        })
    }
}

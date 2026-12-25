//! OAuth loopback redirect flow, PKCE code exchange and single-flight token refresh.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tessari_chat_types::McpOAuthTokens;

use super::error::{McpError, McpResult};
use super::oauth::is_allowed_oauth_url;
use super::oauth_callback::{read_callback_target, write_html_response};
use super::oauth_pkce::constant_time_str_eq;
use super::oauth_types::{validate_iss_response, TokenResponse};
use super::stdio_io::duration_ms_u64;

const MAX_TOKEN_BODY_BYTES: usize = 2 * 1024 * 1024;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn expiry_ms(expires_in: Option<u64>) -> Option<u64> {
    expires_in.map(|s| now_ms().saturating_add(s.saturating_mul(1_000)))
}

fn oauth_err(reason: &str) -> McpError {
    McpError::OAuth {
        reason: reason.to_string(),
    }
}

/// In-flight OAuth authorization bound to a loopback listener (`state` and PKCE held privately).
pub struct StartedOAuthFlow {
    pub(super) auth_url: String,
    pub(super) redirect_uri: String,
    pub(super) state: String,
    pub(super) verifier: String,
    pub(super) client_id: String,
    pub(super) client_secret: Option<String>,
    pub(super) token_endpoint: String,
    pub(super) expected_issuer: String,
    pub(super) iss_supported: Option<bool>,
    pub(super) resource: String,
    pub(super) allow_loopback_http: bool,
    pub(super) http: reqwest::Client,
    pub(super) listener: Option<tokio::net::TcpListener>,
}

impl std::fmt::Debug for StartedOAuthFlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartedOAuthFlow")
            .field("redirect_uri", &self.redirect_uri)
            .field("client_id", &self.client_id)
            .field("expected_issuer", &self.expected_issuer)
            .field("state", &"****")
            .field("verifier", &"****")
            .finish()
    }
}

impl StartedOAuthFlow {
    pub fn auth_url(&self) -> &str {
        &self.auth_url
    }
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Runs loopback callback listener until matching callback, timeout or terminal refusal; exchanges code once.
    pub async fn complete_via_listener(self, budget: Duration) -> McpResult<McpOAuthTokens> {
        tokio::time::timeout(budget, self.run_callback())
            .await
            .map_err(|_| McpError::Timeout {
                method: "oauth_callback".to_string(),
                timeout_ms: duration_ms_u64(budget),
            })?
    }

    async fn run_callback(mut self) -> McpResult<McpOAuthTokens> {
        let listener = self.listener.take().ok_or(McpError::Closed)?;
        loop {
            let (mut stream, _) = listener.accept().await.map_err(|_| McpError::Transport {
                reason: "OAuth loopback listener accept failed".to_string(),
            })?;
            let target = match read_callback_target(&mut stream).await {
                Ok(t) => t,
                Err(_) => {
                    write_html_response(
                        stream,
                        400,
                        "<html><body>Invalid callback request</body></html>",
                    )
                    .await;
                    continue;
                }
            };
            let query_map: BTreeMap<String, String> =
                reqwest::Url::parse(&format!("http://127.0.0.1{target}"))
                    .map(|u| {
                        u.query_pairs()
                            .map(|(k, v)| (k.into_owned(), v.into_owned()))
                            .collect()
                    })
                    .unwrap_or_default();

            let state_ok = query_map
                .get("state")
                .map(|s| constant_time_str_eq(s, &self.state))
                .unwrap_or(false);
            if !state_ok {
                write_html_response(
                    stream,
                    400,
                    "<html><body>OAuth state validation failed</body></html>",
                )
                .await;
                return Err(oauth_err("OAuth callback state mismatch or missing"));
            }

            if let Err(e) = validate_iss_response(
                self.iss_supported,
                query_map.get("iss").map(String::as_str),
                &self.expected_issuer,
            ) {
                // Never act on or display error/error_description on iss mismatch (spec L213).
                write_html_response(
                    stream,
                    400,
                    "<html><body>OAuth issuer validation failed</body></html>",
                )
                .await;
                return Err(e);
            }

            if query_map.contains_key("error") {
                write_html_response(
                    stream,
                    400,
                    "<html><body>Authorization did not complete</body></html>",
                )
                .await;
                return Err(oauth_err(
                    "authorization endpoint returned an error response",
                ));
            }

            let Some(code) = query_map.get("code").filter(|s| !s.is_empty()).cloned() else {
                write_html_response(
                    stream,
                    400,
                    "<html><body>Missing authorization code</body></html>",
                )
                .await;
                return Err(oauth_err("authorization response missing code"));
            };

            // Close listener BEFORE token exchange so callback URL cannot be replayed to listener.
            drop(listener);
            let exchanged = self.exchange_code(code).await;
            match exchanged {
                Ok(tokens) => {
                    write_html_response(stream, 200, "<html><body>Tessari Chat sign-in complete. You can close this window.</body></html>").await;
                    return Ok(tokens);
                }
                Err(e) => {
                    write_html_response(
                        stream,
                        400,
                        "<html><body>Token exchange failed</body></html>",
                    )
                    .await;
                    return Err(e);
                }
            }
        }
    }

    async fn exchange_code(&self, code: String) -> McpResult<McpOAuthTokens> {
        if !is_allowed_oauth_url(&self.token_endpoint, self.allow_loopback_http) {
            return Err(oauth_err("token endpoint URL scheme or host not allowed"));
        }
        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("client_id", self.client_id.as_str()),
            ("code_verifier", self.verifier.as_str()),
            ("resource", self.resource.as_str()),
        ];
        if let Some(cs) = self.client_secret.as_deref() {
            form.push(("client_secret", cs));
        }
        let fut = async {
            self.http
                .post(&self.token_endpoint)
                .form(&form)
                .send()
                .await
                .map_err(|_| McpError::Transport {
                    reason: "token exchange HTTP request failed".to_string(),
                })
        };
        let resp = tokio::time::timeout(Duration::from_secs(15), fut)
            .await
            .map_err(|_| McpError::Timeout {
                method: "token_exchange".to_string(),
                timeout_ms: 15_000,
            })??;
        parse_token_response(
            resp,
            None,
            &self.resource,
            &self.expected_issuer,
            &self.client_id,
            &[],
            true,
        )
        .await
    }
}

pub(super) async fn parse_token_response(
    resp: reqwest::Response,
    prior_refresh: Option<String>,
    resource: &str,
    issuer: &str,
    client_id: &str,
    extra_redact: &[String],
    allow_keep_refresh: bool,
) -> McpResult<McpOAuthTokens> {
    let status = resp.status().as_u16();
    let bytes = tokio::time::timeout(Duration::from_secs(15), resp.bytes())
        .await
        .map_err(|_| McpError::Timeout {
            method: "token_response_read".to_string(),
            timeout_ms: 15_000,
        })?
        .map_err(|_| McpError::Transport {
            reason: "token endpoint response read failed".to_string(),
        })?;
    if bytes.len() > MAX_TOKEN_BODY_BYTES {
        return Err(McpError::FrameTooLarge {
            size: bytes.len(),
            limit: MAX_TOKEN_BODY_BYTES,
        });
    }
    if !(200..300).contains(&status) {
        let err_code = serde_json::from_slice::<ValueErrorProbe>(&bytes)
            .ok()
            .and_then(|p| p.error);
        if err_code.as_deref() == Some("invalid_grant") {
            return Err(oauth_err("invalid_grant"));
        }
        return Err(oauth_err(&format!("token endpoint returned HTTP {status}")));
    }
    let tr: TokenResponse = serde_json::from_slice(&bytes)
        .map_err(|_| oauth_err("token endpoint returned invalid JSON"))?;
    if tr.access_token.trim().is_empty() {
        return Err(oauth_err("token response missing access_token"));
    }
    let refresh_token = match tr.refresh_token.filter(|s| !s.is_empty()) {
        Some(rt) => Some(rt),
        None if allow_keep_refresh => prior_refresh,
        None => None,
    };
    let _ = extra_redact;
    Ok(McpOAuthTokens {
        access_token: tr.access_token,
        refresh_token,
        expires_at_ms: expiry_ms(tr.expires_in),
        resource: resource.to_string(),
        issuer: issuer.to_string(),
        client_id: client_id.to_string(),
    })
}

#[derive(serde::Deserialize)]
struct ValueErrorProbe {
    error: Option<String>,
}

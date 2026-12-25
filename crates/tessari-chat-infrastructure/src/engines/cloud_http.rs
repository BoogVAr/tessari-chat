//! HTTP contract helpers shared by cloud model fetch and connection testing:
//! typed errors with stable category codes, secret redaction before truncation,
//! base URL and own-server guards, exact per-family header sets and URL builders.

use std::collections::BTreeMap;
use std::time::Duration;

use futures::StreamExt;
use tessari_chat_types::{KeyCheck, ProtocolFamily};

/// Anthropic API version header value sent on Anthropic-family requests.
pub const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Bounded cap on upstream bodies read into memory (16 KiB).
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024;

fn val_err(msg: &str) -> CloudFetchError {
    CloudFetchError::Validation {
        detail: msg.to_string(),
    }
}

/// Typed cloud fetch/check error. Display strings carry only pre-redacted text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CloudFetchError {
    /// HTTP 401 without missing-scope marker or 400 invalid-key body.
    #[error("invalid API key: {detail}")]
    InvalidKey {
        /// Pre-redacted detail.
        detail: String,
    },
    /// HTTP 401 caused by insufficient key scopes.
    #[error("key lacks permission: {detail}")]
    MissingPermission {
        /// Pre-redacted detail.
        detail: String,
    },
    /// HTTP 403 access or budget block (never treated as invalid key).
    #[error("access forbidden: {detail}")]
    Forbidden {
        /// Pre-redacted detail.
        detail: String,
    },
    /// HTTP 402 credit or billing limit.
    #[error("payment required: {detail}")]
    PaymentRequired {
        /// Pre-redacted detail.
        detail: String,
    },
    /// HTTP 429 rate limit.
    #[error("rate limited: {detail}")]
    RateLimited {
        /// Pre-redacted detail.
        detail: String,
    },
    /// HTTP 3xx not followed because redirects are disabled.
    #[error("endpoint redirected (HTTP {status})")]
    RedirectRefused {
        /// HTTP status code of the redirect.
        status: u16,
    },
    /// HTTP 404 after any allowed fallback exhausted.
    #[error("model endpoint not found: {detail}")]
    NotFound {
        /// Pre-redacted detail.
        detail: String,
    },
    /// Request or connect budget elapsed.
    #[error("request timed out")]
    Timeout,
    /// DNS, TCP or TLS transport failure.
    #[error("provider unreachable: {detail}")]
    Unreachable {
        /// Pre-redacted detail.
        detail: String,
    },
    /// 2xx body did not match a supported JSON list shape.
    #[error("unexpected response format: {detail}")]
    Malformed {
        /// Pre-redacted detail.
        detail: String,
    },
    /// HTTP 5xx upstream failure.
    #[error("provider server error HTTP {status}: {detail}")]
    UpstreamServer {
        /// HTTP status code.
        status: u16,
        /// Pre-redacted detail.
        detail: String,
    },
    /// Error envelope in body or unmapped non-2xx status.
    #[error("provider returned error: {detail}")]
    UpstreamEnvelope {
        /// Pre-redacted detail.
        detail: String,
    },
    /// Invalid local form or destination settings (refused before network I/O).
    #[error("invalid provider settings: {detail}")]
    Validation {
        /// Static non-secret detail.
        detail: String,
    },
}

impl CloudFetchError {
    /// Stable machine-readable category code.
    pub fn category(&self) -> &'static str {
        match self {
            Self::InvalidKey { .. } => "unauthorized",
            Self::MissingPermission { .. } | Self::Forbidden { .. } => "forbidden",
            Self::PaymentRequired { .. } => "payment_required",
            Self::RateLimited { .. } => "rate_limited",
            Self::RedirectRefused { .. } => "redirect_refused",
            Self::NotFound { .. } => "not_found",
            Self::Timeout => "timeout",
            Self::Unreachable { .. } | Self::UpstreamServer { .. } => "unavailable",
            Self::Malformed { .. } => "malformed_response",
            Self::UpstreamEnvelope { .. } => "upstream_error",
            Self::Validation { .. } => "validation",
        }
    }
}

/// Three-state outcome class of a Test connection probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudTestCategory {
    /// Upstream positively confirmed the key.
    Verified,
    /// Upstream rejected the key itself.
    InvalidKey,
    /// Key validity could not be established (never a fail-open).
    Unverified,
}

/// Result of a Test connection probe with exact non-color status text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudTestOutcome {
    /// Three-state category.
    pub status: CloudTestCategory,
    /// Exact non-color headline (`Key verified` / `Key invalid` / `Not verified: ...`).
    pub status_text: String,
    /// Plain detail and next action without secret material.
    pub detail: String,
}

/// Bounded budgets for fetch and connection check requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudTimeouts {
    /// Per-request total fetch budget (default 30 s).
    pub fetch: Duration,
    /// Per-request total check budget (default 8 s).
    pub check: Duration,
}

impl Default for CloudTimeouts {
    fn default() -> Self {
        Self {
            fetch: Duration::from_secs(30),
            check: Duration::from_secs(8),
        }
    }
}

pub(crate) fn percent_encode_query(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(*b));
            }
            other => {
                out.push('%');
                out.push(char::from(HEX[usize::from(other >> 4)]));
                out.push(char::from(HEX[usize::from(other & 0x0f)]));
            }
        }
    }
    out
}

/// Replaces raw key and its URL-encoded form with `****`.
pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    let mut out = text.replace(secret, "****");
    let encoded = percent_encode_query(secret);
    if !encoded.is_empty() && encoded != secret {
        out = out.replace(&encoded, "****");
    }
    out
}

/// Redacts the full capped text first, then caps to `max_chars` characters.
pub fn redacted_excerpt(text: &str, secret: &str, max_chars: usize) -> String {
    redact_secret(text, secret)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max_chars)
        .collect()
}

fn is_loopback_host(host: &str) -> bool {
    let clean = host.trim_start_matches('[').trim_end_matches(']');
    if clean.eq_ignore_ascii_case("localhost") {
        return true;
    }
    clean
        .parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// Validates a base URL via `reqwest::Url` and returns it without trailing slashes.
pub fn validate_http_base_url(raw: &str) -> Result<String, CloudFetchError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(val_err(
            "Base URL must be non-empty and contain no whitespace",
        ));
    }
    let url = reqwest::Url::parse(trimmed).map_err(|_| val_err("Base URL is not a valid URL"))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(val_err("Base URL scheme must be http or https"));
    }
    if url.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(val_err("Base URL must include a host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(val_err("Base URL must not include userinfo credentials"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(val_err(
            "Base URL must not include a query string or fragment",
        ));
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

/// Refuses a loopback base URL whose port belongs to this app's own `Server`.
pub fn ensure_not_own_server(
    base_url: &str,
    own_server_ports: &[u16],
) -> Result<(), CloudFetchError> {
    let clean = validate_http_base_url(base_url)?;
    let url = reqwest::Url::parse(&clean).map_err(|_| val_err("Base URL is not a valid URL"))?;
    let loopback = url.host_str().map(is_loopback_host).unwrap_or(false);
    if loopback {
        if let Some(port) = url.port_or_known_default() {
            if own_server_ports.contains(&port) {
                return Err(val_err(
                    "Base URL points at this app's own local Server endpoint; choose an external provider or a different local server port",
                ));
            }
        }
    }
    Ok(())
}

fn related_hosts(a: &str, b: &str) -> bool {
    let al = a.to_ascii_lowercase();
    let bl = b.to_ascii_lowercase();
    al == bl || al.ends_with(&format!(".{bl}")) || bl.ends_with(&format!(".{al}"))
}

/// Resolves `key_check` against base URL enforcing relative or related-host rules.
pub fn key_check_url(base_url: &str, check: &KeyCheck) -> Result<String, CloudFetchError> {
    let base = validate_http_base_url(base_url)?;
    match check {
        KeyCheck::Path(p) => {
            let bytes = p.as_bytes();
            if bytes.len() < 2 || bytes[0] != b'/' || bytes[1] == b'/' {
                return Err(val_err("key_check path must start with a single '/'"));
            }
            Ok(format!("{base}{p}"))
        }
        KeyCheck::Url(u) => {
            let parsed = reqwest::Url::parse(u).map_err(|_| val_err("key_check URL is invalid"))?;
            if parsed.scheme() != "https" || !parsed.username().is_empty() {
                return Err(val_err(
                    "key_check absolute URL must be https without userinfo",
                ));
            }
            let base_parsed =
                reqwest::Url::parse(&base).map_err(|_| val_err("Base URL is not a valid URL"))?;
            let base_host = base_parsed.host_str().unwrap_or_default();
            let check_host = parsed.host_str().unwrap_or_default();
            if base_host.is_empty()
                || check_host.is_empty()
                || !related_hosts(base_host, check_host)
            {
                return Err(val_err(
                    "key_check URL host is not a related host of Base URL",
                ));
            }
            Ok((*u).to_string())
        }
    }
}

/// Primary `{base}/models` URL plus `{base}/v1/models` fallback without `v1` segment.
pub fn models_urls(base_url: &str) -> Result<Vec<String>, CloudFetchError> {
    let base = validate_http_base_url(&tessari_chat_types::normalize_kimi_coding_base_url(
        base_url,
    ))?;
    let mut urls = vec![format!("{base}/models")];
    if !base.split('/').any(|seg| seg == "v1") {
        urls.push(format!("{base}/v1/models"));
    }
    Ok(urls)
}

fn finish_headers(
    defaults: Vec<(String, String)>,
    custom_headers: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut map: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (k, v) in defaults {
        map.insert(k.to_ascii_lowercase(), (k, v));
    }
    for (k, v) in custom_headers {
        map.insert(k.to_ascii_lowercase(), (k.clone(), v.clone()));
    }
    map.into_values().collect()
}

/// Model-list GET headers per Atomic `modelsRequest` plus custom headers last.
pub fn build_fetch_headers(
    family: ProtocolFamily,
    api_key: &str,
    custom_headers: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut defaults = vec![("Content-Type".to_string(), "application/json".to_string())];
    if family == ProtocolFamily::AnthropicMessages {
        defaults.push((
            "anthropic-version".to_string(),
            ANTHROPIC_VERSION.to_string(),
        ));
    }
    if !api_key.is_empty() {
        defaults.push(("Authorization".to_string(), format!("Bearer {api_key}")));
        defaults.push(("x-api-key".to_string(), api_key.to_string()));
    }
    finish_headers(defaults, custom_headers)
}

/// OpenAI-family chat POST headers (Bearer only, never `x-api-key`).
pub fn build_chat_headers_openai(
    api_key: &str,
    custom_headers: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut defaults = vec![("Content-Type".to_string(), "application/json".to_string())];
    if !api_key.is_empty() {
        defaults.push(("Authorization".to_string(), format!("Bearer {api_key}")));
    }
    finish_headers(defaults, custom_headers)
}

/// Anthropic-family chat POST headers (`x-api-key` + version, never Bearer).
pub fn build_chat_headers_anthropic(
    api_key: &str,
    custom_headers: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut defaults = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        (
            "anthropic-version".to_string(),
            ANTHROPIC_VERSION.to_string(),
        ),
    ];
    if !api_key.is_empty() {
        defaults.push(("x-api-key".to_string(), api_key.to_string()));
    }
    finish_headers(defaults, custom_headers)
}

/// Key-check GET headers (Bearer plus custom headers only).
pub fn build_key_check_headers(
    api_key: &str,
    custom_headers: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let mut defaults = Vec::new();
    if !api_key.is_empty() {
        defaults.push(("Authorization".to_string(), format!("Bearer {api_key}")));
    }
    finish_headers(defaults, custom_headers)
}

pub(crate) fn build_http_client() -> Result<reqwest::Client, CloudFetchError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| CloudFetchError::Unreachable {
            detail: redacted_excerpt(&e.to_string(), "", 300),
        })
}

pub(crate) async fn send_get_capped(
    client: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
    budget: Duration,
    api_key: &str,
) -> Result<(u16, String), CloudFetchError> {
    let mut req = client.get(url).timeout(budget);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = match tokio::time::timeout(budget, req.send()).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            return Err(if e.is_timeout() {
                CloudFetchError::Timeout
            } else {
                CloudFetchError::Unreachable {
                    detail: redacted_excerpt(&e.to_string(), api_key, 300),
                }
            });
        }
        Err(_) => return Err(CloudFetchError::Timeout),
    };
    let status = resp.status().as_u16();
    let collect = async {
        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        while let Some(next) = stream.next().await {
            let chunk = next.map_err(|e| {
                if e.is_timeout() {
                    CloudFetchError::Timeout
                } else {
                    CloudFetchError::Unreachable {
                        detail: redacted_excerpt(&e.to_string(), api_key, 300),
                    }
                }
            })?;
            let remaining = MAX_BODY_BYTES.saturating_sub(buf.len());
            if chunk.len() >= remaining {
                if let Some(part) = chunk.get(..remaining) {
                    buf.extend_from_slice(part);
                }
                break;
            }
            buf.extend_from_slice(&chunk);
        }
        Ok::<String, CloudFetchError>(String::from_utf8_lossy(&buf).into_owned())
    };
    let body = match tokio::time::timeout(budget, collect).await {
        Ok(inner) => inner?,
        Err(_) => return Err(CloudFetchError::Timeout),
    };
    Ok((status, body))
}

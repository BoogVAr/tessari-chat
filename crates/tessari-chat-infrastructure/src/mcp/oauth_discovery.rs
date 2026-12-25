//! OAuth PRM (RFC 9728) and AS metadata (RFC 8414 / OIDC) discovery with issuer and S256 checks.

use std::time::Duration;

use serde::de::DeserializeOwned;
use tessari_chat_types::OAuthClientConfig;

use super::error::{McpError, McpResult};
use super::oauth::{is_allowed_oauth_url, pkce_s256_supported, DiscoveredAuth, OAuthClient};
use super::oauth_pkce::canonical_resource_uri;
use super::oauth_types::{
    as_metadata_urls, prm_well_known_urls, AsMetadata, ProtectedResourceMetadata,
};
use super::stdio_io::duration_ms_u64;

const META_BUDGET: Duration = Duration::from_secs(10);
const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;

fn origin_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default()
}

async fn get_json_optional<T: DeserializeOwned>(
    http: &reqwest::Client,
    url: &str,
    allow_loopback: bool,
    label: &'static str,
) -> McpResult<Option<T>> {
    if !is_allowed_oauth_url(url, allow_loopback) {
        return Err(McpError::OAuth {
            reason: format!("{label} URL scheme or host not allowed"),
        });
    }
    let fut = async {
        let resp = http
            .get(url)
            .send()
            .await
            .map_err(|_| McpError::Transport {
                reason: format!("{label} HTTP GET failed"),
            })?;
        if resp.status().as_u16() != 200 {
            return Ok(None);
        }
        let bytes = resp.bytes().await.map_err(|_| McpError::Transport {
            reason: format!("{label} response body read failed"),
        })?;
        if bytes.len() > MAX_METADATA_BYTES {
            return Err(McpError::FrameTooLarge {
                size: bytes.len(),
                limit: MAX_METADATA_BYTES,
            });
        }
        let parsed = serde_json::from_slice::<T>(&bytes).map_err(|_| McpError::OAuth {
            reason: format!("{label} returned invalid JSON"),
        })?;
        Ok(Some(parsed))
    };
    tokio::time::timeout(META_BUDGET, fut)
        .await
        .map_err(|_| McpError::Timeout {
            method: label.to_string(),
            timeout_ms: duration_ms_u64(META_BUDGET),
        })?
}

fn validate_as_metadata(md: &AsMetadata, allow_loopback: bool) -> McpResult<()> {
    if !pkce_s256_supported(md.code_challenge_methods_supported.as_deref()) {
        return Err(McpError::OAuth {
            reason: "authorization server does not advertise PKCE S256".to_string(),
        });
    }
    if !is_allowed_oauth_url(&md.authorization_endpoint, allow_loopback)
        || !is_allowed_oauth_url(&md.token_endpoint, allow_loopback)
    {
        return Err(McpError::OAuth {
            reason: "AS authorization/token endpoint URL not allowed".to_string(),
        });
    }
    if let Some(reg) = md
        .registration_endpoint
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        if !is_allowed_oauth_url(reg, allow_loopback) {
            return Err(McpError::OAuth {
                reason: "AS registration endpoint URL not allowed".to_string(),
            });
        }
    }
    Ok(())
}

fn extract_rm_from_challenge(header_val: &str) -> Option<String> {
    let needle = "resource_metadata=\"";
    let start = header_val.find(needle)? + needle.len();
    let rest = &header_val[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

impl OAuthClient {
    async fn probe_www_authenticate_rm(&self, server_url: &str) -> Option<String> {
        if !is_allowed_oauth_url(server_url, self.inner.allow_loopback_http) {
            return None;
        }
        let fut = self.inner.http.get(server_url).send();
        let resp = tokio::time::timeout(Duration::from_secs(5), fut)
            .await
            .ok()?
            .ok()?;
        if resp.status().as_u16() != 401 {
            return None;
        }
        let w = resp.headers().get("www-authenticate")?.to_str().ok()?;
        let rm = extract_rm_from_challenge(w)?;
        if is_allowed_oauth_url(&rm, self.inner.allow_loopback_http) {
            Some(rm)
        } else {
            None
        }
    }
}

impl OAuthClient {
    pub(super) async fn fetch_as_metadata_for_issuer(&self, issuer: &str) -> McpResult<AsMetadata> {
        for url in as_metadata_urls(issuer) {
            if let Some(md) = get_json_optional::<AsMetadata>(
                &self.inner.http,
                &url,
                self.inner.allow_loopback_http,
                "AS metadata",
            )
            .await?
            {
                if md.issuer != issuer {
                    return Err(McpError::OAuth {
                        reason: "AS metadata issuer mismatch".to_string(),
                    });
                }
                validate_as_metadata(&md, self.inner.allow_loopback_http)?;
                return Ok(md);
            }
        }
        Err(McpError::OAuth {
            reason: "authorization server metadata discovery failed".to_string(),
        })
    }

    /// Discovers validated PRM + AS metadata honoring manual URL, `resource_metadata` header URL then well-knowns.
    pub async fn discover(
        &self,
        server_url: &str,
        oauth_cfg: &OAuthClientConfig,
        resource_metadata_url: Option<&str>,
        _scope_hint: Option<&str>,
    ) -> McpResult<DiscoveredAuth> {
        let resource = canonical_resource_uri(server_url)?;

        if let Some(manual) = oauth_cfg
            .auth_server_metadata_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let md = get_json_optional::<AsMetadata>(
                &self.inner.http,
                manual,
                self.inner.allow_loopback_http,
                "manual AS metadata",
            )
            .await?
            .ok_or_else(|| McpError::OAuth {
                reason: "manual auth_server_metadata_url not found".to_string(),
            })?;
            if md.issuer.trim().is_empty() {
                return Err(McpError::OAuth {
                    reason: "AS metadata missing issuer".to_string(),
                });
            }
            validate_as_metadata(&md, self.inner.allow_loopback_http)?;
            let issuer = md.issuer.clone();
            return Ok(DiscoveredAuth {
                issuer,
                metadata: md,
                resource,
            });
        }

        let mut prm_urls: Vec<String> = Vec::new();
        if let Some(rm) = resource_metadata_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if is_allowed_oauth_url(rm, self.inner.allow_loopback_http) {
                prm_urls.push(rm.to_string());
            }
        }
        for u in prm_well_known_urls(server_url) {
            if !prm_urls.contains(&u) {
                prm_urls.push(u);
            }
        }

        let mut prm_found: Option<ProtectedResourceMetadata> = None;
        for u in &prm_urls {
            match get_json_optional::<ProtectedResourceMetadata>(
                &self.inner.http,
                u,
                self.inner.allow_loopback_http,
                "PRM",
            )
            .await
            {
                Ok(Some(p)) => {
                    prm_found = Some(p);
                    break;
                }
                Ok(None) => {}
                Err(McpError::Timeout { .. }) | Err(McpError::Transport { .. }) => {}
                Err(e) => return Err(e),
            }
        }

        if prm_found.is_none() {
            if let Some(rm_url) = self.probe_www_authenticate_rm(server_url).await {
                if let Ok(Some(p)) = get_json_optional::<ProtectedResourceMetadata>(
                    &self.inner.http,
                    &rm_url,
                    self.inner.allow_loopback_http,
                    "PRM",
                )
                .await
                {
                    prm_found = Some(p);
                }
            }
        }

        let (as_servers, prm_resource) = match prm_found {
            Some(p) => {
                let servers = if p.authorization_servers.is_empty() {
                    vec![origin_of(server_url)]
                } else {
                    p.authorization_servers
                };
                (servers, p.resource)
            }
            None => (vec![origin_of(server_url)], None),
        };
        if let Some(pr) = prm_resource.filter(|s| !s.trim().is_empty()) {
            let canonical_pr = canonical_resource_uri(&pr)?;
            if canonical_pr != resource {
                return Err(McpError::OAuth {
                    reason: "PRM resource does not match requested server resource".to_string(),
                });
            }
        }

        for issuer in as_servers {
            for meta_url in as_metadata_urls(&issuer) {
                if !is_allowed_oauth_url(&meta_url, self.inner.allow_loopback_http) {
                    continue;
                }
                let md_opt = match get_json_optional::<AsMetadata>(
                    &self.inner.http,
                    &meta_url,
                    self.inner.allow_loopback_http,
                    "AS metadata",
                )
                .await
                {
                    Ok(v) => v,
                    Err(McpError::Timeout { .. }) | Err(McpError::Transport { .. }) => None,
                    Err(e) => return Err(e),
                };
                if let Some(md) = md_opt {
                    if md.issuer != issuer {
                        return Err(McpError::OAuth {
                            reason: "AS metadata issuer mismatch".to_string(),
                        });
                    }
                    validate_as_metadata(&md, self.inner.allow_loopback_http)?;
                    let validated_issuer = md.issuer.clone();
                    return Ok(DiscoveredAuth {
                        issuer: validated_issuer,
                        metadata: md,
                        resource,
                    });
                }
            }
        }
        Err(McpError::OAuth {
            reason: "authorization server metadata discovery failed".to_string(),
        })
    }
}

//! OAuth client metadata types and pure security predicates (`state`/`iss`/S256/URL/registration).

use serde::{Deserialize, Serialize};
use tessari_chat_types::MCP_SECRET_MASK;

use super::error::{McpError, McpResult};

/// RFC 9728 Protected Resource Metadata subset used by MCP clients.
#[derive(Debug, Clone, Deserialize)]
pub struct ProtectedResourceMetadata {
    /// Canonical resource identifier.
    pub resource: Option<String>,
    /// Authorization server issuer identifiers.
    pub authorization_servers: Vec<String>,
    /// Advertised scopes for the resource.
    pub scopes_supported: Option<Vec<String>>,
}

/// RFC 8414 / OIDC authorization server metadata subset.
#[derive(Debug, Clone, Deserialize)]
pub struct AsMetadata {
    /// Issuer identifier (must equal the issuer used to construct the well-known URL).
    pub issuer: String,
    /// Authorization endpoint URL.
    pub authorization_endpoint: String,
    /// Token endpoint URL.
    pub token_endpoint: String,
    /// Optional dynamic client registration endpoint URL.
    pub registration_endpoint: Option<String>,
    /// Advertised PKCE code challenge methods.
    pub code_challenge_methods_supported: Option<Vec<String>>,
    /// RFC 9207 metadata flag for `iss` in authorization responses.
    pub authorization_response_iss_parameter_supported: Option<bool>,
    /// CIMD advertisement flag.
    pub client_id_metadata_document_supported: Option<bool>,
    /// Supported OAuth scopes.
    pub scopes_supported: Option<Vec<String>>,
}

/// Discovery result with validated metadata and canonical resource URI.
#[derive(Debug, Clone)]
pub struct DiscoveredAuth {
    /// Exact validated issuer identifier.
    pub issuer: String,
    /// Validated AS metadata.
    pub metadata: AsMetadata,
    /// RFC 8707 canonical resource URI of the target MCP endpoint.
    pub resource: String,
}

/// Client registration priority choice (pure predicate output).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientRegistrationChoice {
    /// User supplied pre-registered `client_id` (no DCR or CIMD lookup).
    UserClientId,
    /// Client ID Metadata Document URL used directly as `client_id`.
    Cimd { client_id_url: String },
    /// Dynamic Client Registration against AS `registration_endpoint`.
    DynamicRegistration,
    /// No automatic method available -> user must supply manual `client_id`.
    NeedsManualClientId,
}

/// Token endpoint JSON response (tokens never derived in Debug).
#[derive(Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: Option<String>,
    pub expires_in: Option<u64>,
    pub refresh_token: Option<String>,
}

impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponse")
            .field("access_token", &MCP_SECRET_MASK)
            .field("token_type", &self.token_type)
            .field("expires_in", &self.expires_in)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| MCP_SECRET_MASK),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct DcrResponse {
    pub client_id: String,
    pub client_secret: Option<String>,
}

/// DCR request body per MCP native public client profile.
#[derive(Serialize)]
pub struct DcrRequest<'a> {
    pub client_name: &'a str,
    pub redirect_uris: Vec<String>,
    pub grant_types: Vec<&'static str>,
    pub response_types: Vec<&'static str>,
    pub application_type: &'static str,
    pub token_endpoint_auth_method: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<&'a str>,
}

/// Returns true only when URL is `https` or (when allowed) loopback `http` without userinfo.
pub fn is_allowed_oauth_url(url: &str, allow_loopback_http: bool) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else {
        return false;
    };
    if !u.username().is_empty() || u.password().is_some() || u.host_str().is_none() {
        return false;
    }
    match u.scheme() {
        "https" => true,
        "http" => {
            if !allow_loopback_http {
                return false;
            }
            matches!(
                u.host_str(),
                Some("127.0.0.1" | "localhost" | "::1" | "[::1]")
            )
        }
        _ => false,
    }
}

pub fn validate_iss_response(
    iss_supported: Option<bool>,
    response_iss: Option<&str>,
    expected_issuer: &str,
) -> McpResult<()> {
    match (iss_supported.unwrap_or(false), response_iss) {
        (true, None) => Err(McpError::OAuth {
            reason: "authorization response missing required iss parameter".to_string(),
        }),
        (_, Some(value)) => {
            if value == expected_issuer {
                Ok(())
            } else {
                Err(McpError::OAuth {
                    reason: "authorization response iss mismatch".to_string(),
                })
            }
        }
        (false, None) => Ok(()),
    }
}

pub fn pkce_s256_supported(methods: Option<&[String]>) -> bool {
    methods
        .map(|m| m.iter().any(|s| s == "S256"))
        .unwrap_or(false)
}

pub fn choose_client_registration(
    user_client_id: Option<&str>,
    client_metadata_url: Option<&str>,
    cimd_supported: bool,
    registration_endpoint: Option<&str>,
) -> ClientRegistrationChoice {
    if user_client_id
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        return ClientRegistrationChoice::UserClientId;
    }
    if cimd_supported {
        if let Some(cimd_url) = client_metadata_url {
            let is_https = reqwest::Url::parse(cimd_url)
                .ok()
                .map(|u| {
                    u.scheme() == "https"
                        && u.username().is_empty()
                        && u.password().is_none()
                        && u.host_str().is_some()
                })
                .unwrap_or(false);
            if is_https {
                return ClientRegistrationChoice::Cimd {
                    client_id_url: cimd_url.to_string(),
                };
            }
        }
    }
    if registration_endpoint
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        return ClientRegistrationChoice::DynamicRegistration;
    }
    ClientRegistrationChoice::NeedsManualClientId
}

pub fn as_metadata_urls(issuer: &str) -> Vec<String> {
    let Ok(u) = reqwest::Url::parse(issuer) else {
        return Vec::new();
    };
    let origin = u.origin().ascii_serialization();
    if origin.is_empty() {
        return Vec::new();
    }
    let trimmed = u.path().trim_matches('/');
    if trimmed.is_empty() {
        return vec![
            format!("{origin}/.well-known/oauth-authorization-server"),
            format!("{origin}/.well-known/openid-configuration"),
        ];
    }
    vec![
        format!("{origin}/.well-known/oauth-authorization-server/{trimmed}"),
        format!("{origin}/.well-known/openid-configuration/{trimmed}"),
        format!(
            "{}/.well-known/openid-configuration",
            issuer.trim_end_matches('/')
        ),
    ]
}

pub fn prm_well_known_urls(resource_url: &str) -> Vec<String> {
    let Ok(u) = reqwest::Url::parse(resource_url) else {
        return Vec::new();
    };
    let origin = u.origin().ascii_serialization();
    if origin.is_empty() {
        return Vec::new();
    }
    let trimmed = u.path().trim_matches('/');
    let root = format!("{origin}/.well-known/oauth-protected-resource");
    if trimmed.is_empty() {
        vec![root]
    } else {
        vec![
            format!("{origin}/.well-known/oauth-protected-resource/{trimmed}"),
            root,
        ]
    }
}

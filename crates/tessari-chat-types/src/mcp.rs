//! Shared MCP configuration value types used by storage, infrastructure and app.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Mask string used in UI DTOs in place of secret values.
pub const MCP_SECRET_MASK: &str = "****";

/// MCP transport kind stored per server config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpTransport {
    /// Local child process speaking newline-delimited JSON-RPC over stdio.
    Stdio,
    /// Remote Streamable HTTP endpoint.
    Http,
}

impl McpTransport {
    /// Lowercase config tag (`stdio` or `http`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
        }
    }
}

impl fmt::Display for McpTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Authentication mode for connecting to an MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpAuthMode {
    /// No OAuth flow (static `headers` or no auth).
    #[default]
    None,
    /// OAuth 2.1 authorization-code with PKCE `S256` for remote HTTP servers.
    OAuth,
}

/// OAuth client options stored for a remote MCP server.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuthClientConfig {
    /// Pre-registered OAuth client id, when supplied by the user.
    pub client_id: Option<String>,
    /// Optional client secret (never logged or rendered unmasked).
    pub client_secret: Option<String>,
    /// Requested OAuth scope.
    pub scope: Option<String>,
    /// Fixed loopback callback port; `None` uses an OS-assigned ephemeral port.
    pub callback_port: Option<u16>,
    /// Explicit redirect URI override.
    pub redirect_uri: Option<String>,
    /// Client ID Metadata Document URL (CIMD) when advertised by the server.
    pub client_metadata_url: Option<String>,
    /// Manual authorization-server metadata URL override for discovery.
    pub auth_server_metadata_url: Option<String>,
}

impl fmt::Debug for OAuthClientConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthClientConfig")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| MCP_SECRET_MASK),
            )
            .field("scope", &self.scope)
            .field("callback_port", &self.callback_port)
            .field("redirect_uri", &self.redirect_uri)
            .field("client_metadata_url", &self.client_metadata_url)
            .field("auth_server_metadata_url", &self.auth_server_metadata_url)
            .finish()
    }
}

/// Caller-supplied MCP server settings for create/update/import.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerDraft {
    /// Unique non-empty display name (trimmed on save).
    pub name: String,
    /// Transport kind (`stdio` or `http`).
    pub transport: McpTransport,
    /// Executable command for `stdio` transport.
    pub command: Option<String>,
    /// Arguments passed verbatim (never shell-concatenated) to `command`.
    pub args: Vec<String>,
    /// Optional working directory for `stdio` child.
    pub cwd: Option<String>,
    /// Environment variables for `stdio` child (secrets masked in views).
    pub env: BTreeMap<String, String>,
    /// Endpoint URL for `http` transport (`http` or `https`).
    pub url: Option<String>,
    /// Static HTTP headers (secrets masked in views).
    pub headers: BTreeMap<String, String>,
    /// Whether auto-connect policy may connect this server.
    pub enabled: bool,
    /// Authentication mode.
    pub auth_mode: McpAuthMode,
    /// OAuth client options when `auth_mode` is `OAuth` or imported.
    pub oauth_config: OAuthClientConfig,
    /// Protocol era selector: `auto` | `legacy` | `2026-07-28`.
    pub protocol: String,
    /// Optional per-request tool-call timeout override in milliseconds.
    pub timeout_ms: Option<u64>,
}

impl Default for McpServerDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            transport: McpTransport::Stdio,
            command: None,
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            enabled: false,
            auth_mode: McpAuthMode::None,
            oauth_config: OAuthClientConfig::default(),
            protocol: "auto".to_string(),
            timeout_ms: None,
        }
    }
}

impl fmt::Debug for McpServerDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServerDraft")
            .field("name", &self.name)
            .field("transport", &self.transport)
            .field("command", &self.command)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .field("url", &self.url)
            .field("header_keys", &self.headers.keys().collect::<Vec<_>>())
            .field("enabled", &self.enabled)
            .field("auth_mode", &self.auth_mode)
            .field("oauth_config", &self.oauth_config)
            .field("protocol", &self.protocol)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

/// OAuth token bundle for one MCP server (internal storage only; never on UI views).
#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthTokens {
    /// Bearer access token value.
    pub access_token: String,
    /// Optional rotating refresh token.
    pub refresh_token: Option<String>,
    /// Optional access-token expiry timestamp (unix ms).
    pub expires_at_ms: Option<u64>,
    /// RFC 8707 canonical resource URI this token set is audience-bound to.
    pub resource: String,
    /// Authorization server issuer this token set is bound to.
    pub issuer: String,
    /// OAuth client id used to obtain these tokens.
    pub client_id: String,
}

impl fmt::Debug for McpOAuthTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpOAuthTokens")
            .field("access_token", &MCP_SECRET_MASK)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| MCP_SECRET_MASK),
            )
            .field("expires_at_ms", &self.expires_at_ms)
            .field("resource", &self.resource)
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .finish()
    }
}

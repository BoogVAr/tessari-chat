//! MCP server DB row representation (exact stored record).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use tessari_chat_types::{McpAuthMode, McpTransport, OAuthClientConfig, MCP_SECRET_MASK};

/// Stored schema version for MCP server rows.
pub const MCP_SERVER_SCHEMA_VERSION: u32 = 1;

/// OAuth tokens persisted for one MCP server (never exposed in list UI views).
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct OAuthTokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at_ms: Option<u64>,
    #[serde(default)]
    pub resource: String,
    pub issuer: String,
    pub client_id: String,
}

impl fmt::Debug for OAuthTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthTokens")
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

/// Stored MCP server row keyed by `id` (`uuid` v4 string).
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct McpServerEntity {
    pub id: String,
    pub name: String,
    pub transport: McpTransport,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub url: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub enabled: bool,
    pub auth_mode: McpAuthMode,
    pub oauth_config: OAuthClientConfig,
    pub protocol: String,
    pub timeout_ms: Option<u64>,
    pub schema_version: u32,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub oauth_tokens: Option<OAuthTokens>,
}

impl Default for McpServerEntity {
    fn default() -> Self {
        Self {
            id: String::new(),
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
            schema_version: MCP_SERVER_SCHEMA_VERSION,
            created_at_ms: 0,
            updated_at_ms: 0,
            oauth_tokens: None,
        }
    }
}

impl fmt::Debug for McpServerEntity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServerEntity")
            .field("id", &self.id)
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
            .field("schema_version", &self.schema_version)
            .field("created_at_ms", &self.created_at_ms)
            .field("updated_at_ms", &self.updated_at_ms)
            .field("oauth_tokens", &self.oauth_tokens)
            .finish()
    }
}

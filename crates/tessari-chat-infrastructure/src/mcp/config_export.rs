//! Canonical `mcpServers` JSON export from typed drafts (never carries OAuth tokens).

use std::collections::BTreeMap;

use serde::Serialize;
use tessari_chat_types::{McpAuthMode, McpServerDraft, OAuthClientConfig};

use super::config::McpConfigError;

/// Serializes drafts to canonical `{"mcpServers": {...}}` JSON.
/// OAuth access/refresh tokens cannot appear because drafts never carry them.
pub fn export_mcp_json(drafts: &[McpServerDraft]) -> Result<String, McpConfigError> {
    #[derive(Serialize)]
    struct ExportOAuth {
        #[serde(rename = "clientId", skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
        #[serde(rename = "clientSecret", skip_serializing_if = "Option::is_none")]
        client_secret: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        #[serde(rename = "callbackPort", skip_serializing_if = "Option::is_none")]
        callback_port: Option<u16>,
        #[serde(rename = "redirectUri", skip_serializing_if = "Option::is_none")]
        redirect_uri: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        client_metadata_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        auth_server_metadata_url: Option<String>,
    }

    #[derive(Serialize)]
    struct ExportEntry {
        #[serde(rename = "type")]
        kind: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        headers: BTreeMap<String, String>,
        enabled: bool,
        protocol: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        timeout: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        oauth: Option<ExportOAuth>,
    }

    #[derive(Serialize)]
    struct Root {
        #[serde(rename = "mcpServers")]
        mcp_servers: BTreeMap<String, ExportEntry>,
    }

    let mut map = BTreeMap::new();
    for d in drafts {
        let oauth = if d.auth_mode == McpAuthMode::OAuth
            || d.oauth_config != OAuthClientConfig::default()
        {
            Some(ExportOAuth {
                client_id: d.oauth_config.client_id.clone(),
                client_secret: d.oauth_config.client_secret.clone(),
                scope: d.oauth_config.scope.clone(),
                callback_port: d.oauth_config.callback_port,
                redirect_uri: d.oauth_config.redirect_uri.clone(),
                client_metadata_url: d.oauth_config.client_metadata_url.clone(),
                auth_server_metadata_url: d.oauth_config.auth_server_metadata_url.clone(),
            })
        } else {
            None
        };
        map.insert(
            d.name.clone(),
            ExportEntry {
                kind: d.transport.as_str(),
                command: d.command.clone(),
                args: d.args.clone(),
                cwd: d.cwd.clone(),
                env: d.env.clone(),
                url: d.url.clone(),
                headers: d.headers.clone(),
                enabled: d.enabled,
                protocol: d.protocol.clone(),
                timeout: d.timeout_ms,
                oauth,
            },
        );
    }
    serde_json::to_string_pretty(&Root { mcp_servers: map }).map_err(|e| {
        McpConfigError::InvalidJson {
            message: format!("export serialization failed: {e}"),
        }
    })
}

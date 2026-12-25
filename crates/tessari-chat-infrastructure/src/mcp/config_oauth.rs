//! OAuth client options parsing for MCP JSON server entries.

use serde_json::Map;
use serde_json::Value;
use tessari_chat_types::{McpAuthMode, OAuthClientConfig};

use super::config::{field_err, McpConfigError};

pub(super) fn parse_oauth(
    prefix: &str,
    obj: &Map<String, Value>,
) -> Result<(McpAuthMode, OAuthClientConfig), McpConfigError> {
    let mut cfg = OAuthClientConfig::default();

    // Flat VS Code `oauthClientId` support outside nested oauth object.
    if let Some(v) = obj.get("oauthClientId") {
        if !v.is_null() {
            let s = v
                .as_str()
                .ok_or_else(|| field_err(format!("{prefix}.oauthClientId"), "expected string"))?;
            cfg.client_id = Some(s.to_string());
        }
    }

    match obj.get("oauth") {
        None | Some(Value::Null) => {
            let mode = if cfg.client_id.is_some() {
                McpAuthMode::OAuth
            } else {
                McpAuthMode::None
            };
            Ok((mode, cfg))
        }
        Some(Value::Bool(false)) => Ok((McpAuthMode::None, OAuthClientConfig::default())),
        Some(Value::Object(m)) => {
            let pick_inner = |names: &[&str]| -> Result<Option<String>, McpConfigError> {
                for n in names {
                    if let Some(v) = m.get(*n) {
                        if !v.is_null() {
                            let s = v.as_str().ok_or_else(|| {
                                field_err(
                                    format!("{prefix}.oauth.{n}"),
                                    "expected string OAuth field",
                                )
                            })?;
                            return Ok(Some(s.to_string()));
                        }
                    }
                }
                Ok(None)
            };
            cfg.client_id = pick_inner(&["clientId", "client_id"])?.or(cfg.client_id);
            cfg.client_secret = pick_inner(&["clientSecret", "client_secret"])?;
            cfg.scope = pick_inner(&["scope"])?;
            cfg.redirect_uri = pick_inner(&["redirectUri", "redirect_uri"])?;
            cfg.client_metadata_url = pick_inner(&["client_metadata_url", "clientMetadataUrl"])?;
            cfg.auth_server_metadata_url =
                pick_inner(&["auth_server_metadata_url", "authServerMetadataUrl"])?;
            for port_key in ["callbackPort", "callback_port"] {
                if let Some(pv) = m.get(port_key) {
                    if !pv.is_null() {
                        let raw = pv.as_u64().ok_or_else(|| {
                            field_err(
                                format!("{prefix}.oauth.{port_key}"),
                                "expected integer port",
                            )
                        })?;
                        let port = u16::try_from(raw).ok().filter(|p| *p > 0).ok_or_else(|| {
                            field_err(
                                format!("{prefix}.oauth.{port_key}"),
                                "port must be an integer in 1..=65535",
                            )
                        })?;
                        cfg.callback_port = Some(port);
                    }
                }
            }
            Ok((McpAuthMode::OAuth, cfg))
        }
        Some(_) => Err(field_err(
            format!("{prefix}.oauth"),
            "expected OAuth object or false",
        )),
    }
}

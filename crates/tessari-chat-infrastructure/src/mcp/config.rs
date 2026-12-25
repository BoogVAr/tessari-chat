//! Pure MCP JSON configuration import/export normalization and connect-time expansion.
//!
//! Supported roots: `mcpServers` (Claude Code / portable), `servers` (VS Code editor),
//! OpenCode v1 `mcp` direct map, OpenCode v2 `mcp.servers`, and a single server entry
//! object when `single_name` is supplied. Never expands variables or touches storage.

use serde_json::Value;
use tessari_chat_types::McpServerDraft;
use thiserror::Error;

use super::config_entry::{is_server_entry_obj, parse_entry, parse_map_entries, positive_u64};
pub use super::config_export::export_mcp_json;

/// Maximum JSON import document size in bytes (2 MiB).
pub const MAX_JSON_IMPORT_BYTES: usize = 2 * 1024 * 1024;

/// Credential host environment variable names never read by remote URL/header
/// expansion (values are treated as empty so pasted configs cannot exfiltrate them).
pub const REMOTE_CREDENTIAL_ENV_BLOCKLIST: [&str; 9] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "AWS_BEARER_TOKEN_BEDROCK",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "TESSARI_AM_TOKEN",
    "NPM_TOKEN",
    "HTTPS_PROXY",
];

/// Typed JSON configuration import/export error with field-specific path.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum McpConfigError {
    /// Input document exceeded `MAX_JSON_IMPORT_BYTES`.
    #[error("input JSON too large: {bytes} bytes exceeds limit of {limit} bytes")]
    InputTooLarge {
        /// Actual byte length.
        bytes: usize,
        /// Allowed maximum in bytes.
        limit: usize,
    },
    /// Input was not valid JSON.
    #[error("invalid JSON: {message}")]
    InvalidJson {
        /// Parse error category message (serde position line/column only).
        message: String,
    },
    /// Top-level JSON shape did not contain a recognizable server map or single entry.
    #[error("unsupported JSON root: {reason}")]
    MissingRoot {
        /// Explanation without echoing config values.
        reason: String,
    },
    /// A specific config field was invalid.
    #[error("{field}: {reason}")]
    Field {
        /// Dotted field path, e.g. `servers.foo.command`.
        field: String,
        /// Non-secret reason (never includes secret values or URL query tokens).
        reason: String,
    },
}

/// Result of a successful pure JSON import parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMcpImport {
    /// Validated normalized drafts (not expanded; not yet persisted).
    pub servers: Vec<McpServerDraft>,
}

pub(super) fn field_err(field: impl Into<String>, reason: impl Into<String>) -> McpConfigError {
    McpConfigError::Field {
        field: field.into(),
        reason: reason.into(),
    }
}

/// Whether a host env variable name is on the remote credential blocklist.
pub fn is_blocked_host_env(name: &str) -> bool {
    REMOTE_CREDENTIAL_ENV_BLOCKLIST.contains(&name)
}

/// Expands `${VAR}` and `${VAR:-default}` templates at connect time only.
///
/// When `apply_blocklist` is `true` (remote `url`/`headers` expansion), names on
/// `REMOTE_CREDENTIAL_ENV_BLOCKLIST` resolve to empty even if `lookup` returns a value
/// and ignore any `:-default` suffix, matching Claude Code's documented rule.
pub fn expand_string_template(
    value: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    apply_blocklist: bool,
) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end_rel) = after.find('}') else {
            // Unclosed template: keep literal tail as-is (no panic on hostile input).
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = &after[..end_rel];
        rest = &after[end_rel + 1..];
        let (name, default_val) = match inner.split_once(":-") {
            Some((n, d)) => (n, Some(d)),
            None => (inner, None),
        };
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            // Not a plain variable reference: emit literal `${...}` unchanged.
            out.push_str("${");
            out.push_str(inner);
            out.push('}');
            continue;
        }
        if apply_blocklist && is_blocked_host_env(name) {
            continue;
        }
        match lookup(name) {
            Some(v) if !v.is_empty() => out.push_str(&v),
            _ => {
                if let Some(d) = default_val {
                    out.push_str(d);
                }
            }
        }
    }
    out.push_str(rest);
    out
}

/// Parses MCP server JSON text into normalized, unexpanded drafts without side effects.
pub fn parse_mcp_json(
    input: &str,
    single_name: Option<&str>,
) -> Result<ParsedMcpImport, McpConfigError> {
    if input.len() > MAX_JSON_IMPORT_BYTES {
        return Err(McpConfigError::InputTooLarge {
            bytes: input.len(),
            limit: MAX_JSON_IMPORT_BYTES,
        });
    }
    // Boundary parse into Value is intentional: untrusted user JSON has heterogeneous
    // dialect shapes and requires per-field-path error reporting.
    let root_val: Value = serde_json::from_str(input).map_err(|e| McpConfigError::InvalidJson {
        message: format!("line {} column {}", e.line(), e.column()),
    })?;
    let root = root_val
        .as_object()
        .ok_or_else(|| McpConfigError::MissingRoot {
            reason: "top-level JSON value must be an object".to_string(),
        })?;

    // 1. Canonical `mcpServers` map.
    if let Some(ms) = root.get("mcpServers") {
        let map = ms
            .as_object()
            .ok_or_else(|| field_err("mcpServers", "expected object map of MCP server entries"))?;
        return Ok(ParsedMcpImport {
            servers: parse_map_entries("mcpServers", map, None)?,
        });
    }

    // 2. OpenCode `mcp` root (v1 direct map, v2 `{servers, timeout}`, or single server object).
    if let Some(mcp_val) = root.get("mcp") {
        if let Some(mcp_obj) = mcp_val.as_object() {
            if is_server_entry_obj(mcp_obj) {
                let name = single_name.ok_or_else(|| {
                    field_err(
                        "mcp",
                        "single server entry under mcp requires an explicit server name",
                    )
                })?;
                let s = parse_entry("mcp", name, mcp_obj, None)?;
                return Ok(ParsedMcpImport { servers: vec![s] });
            }
            let is_v2_servers = mcp_obj
                .get("servers")
                .and_then(Value::as_object)
                .map(|servers_obj| !is_server_entry_obj(servers_obj))
                .unwrap_or(false);
            if is_v2_servers {
                let wrapper_timeout = mcp_obj
                    .get("timeout")
                    .and_then(Value::as_object)
                    .and_then(|t| t.get("execution"))
                    .and_then(positive_u64);
                let map = mcp_obj
                    .get("servers")
                    .and_then(Value::as_object)
                    .ok_or_else(|| field_err("mcp.servers", "expected object map"))?;
                return Ok(ParsedMcpImport {
                    servers: parse_map_entries("mcp.servers", map, wrapper_timeout)?,
                });
            }
            return Ok(ParsedMcpImport {
                servers: parse_map_entries("mcp", mcp_obj, None)?,
            });
        }
        return Err(field_err("mcp", "expected object for OpenCode mcp config"));
    }

    // 3. Top-level `servers` map (VS Code editor format or bare server map).
    if let Some(sv) = root.get("servers") {
        if let Some(map) = sv.as_object() {
            if !is_server_entry_obj(map) {
                return Ok(ParsedMcpImport {
                    servers: parse_map_entries("servers", map, None)?,
                });
            }
        }
    }

    // 4. Single server object with explicit caller-supplied name.
    if is_server_entry_obj(root) {
        let name = single_name.ok_or_else(|| {
            field_err(
                "name",
                "single server JSON object requires an explicit server name",
            )
        })?;
        let s = parse_entry("server", name, root, None)?;
        return Ok(ParsedMcpImport { servers: vec![s] });
    }

    Err(McpConfigError::MissingRoot {
        reason: "expected mcpServers, servers or mcp map, or a server object with command/url"
            .to_string(),
    })
}

//! Per-server entry normalization and field-specific validation for JSON import.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use tessari_chat_types::{McpServerDraft, McpTransport};

use super::config::{field_err, McpConfigError};
use super::config_oauth::parse_oauth;

fn value_contains_input_prompt(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains("${input:"),
        Value::Array(items) => items.iter().any(value_contains_input_prompt),
        Value::Object(map) => map.values().any(value_contains_input_prompt),
        _ => false,
    }
}

fn check_input_prompts(prefix: &str, obj: &Map<String, Value>) -> Result<(), McpConfigError> {
    for (k, v) in obj {
        if value_contains_input_prompt(v) {
            let key_field = if k == "args" {
                // Find exact array index when inside args for precise field path.
                match v {
                    Value::Array(arr) => arr
                        .iter()
                        .position(value_contains_input_prompt)
                        .map(|idx| format!("{prefix}.{k}[{idx}]"))
                        .unwrap_or_else(|| format!("{prefix}.{k}")),
                    _ => format!("{prefix}.{k}"),
                }
            } else if k == "env" || k == "environment" || k == "headers" {
                match v {
                    Value::Object(m) => m
                        .iter()
                        .find(|(_, val)| value_contains_input_prompt(val))
                        .map(|(sub, _)| format!("{prefix}.{k}.{sub}"))
                        .unwrap_or_else(|| format!("{prefix}.{k}")),
                    _ => format!("{prefix}.{k}"),
                }
            } else {
                format!("{prefix}.{k}")
            };
            return Err(field_err(
                key_field,
                "${input:...} prompt variables are not supported",
            ));
        }
    }
    Ok(())
}

pub(super) fn is_server_entry_obj(obj: &Map<String, Value>) -> bool {
    obj.contains_key("type") || obj.contains_key("command") || obj.contains_key("url")
}

fn opt_string(
    prefix: &str,
    key: &str,
    v: Option<&Value>,
) -> Result<Option<String>, McpConfigError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(field_err(format!("{prefix}.{key}"), "expected string")),
    }
}

fn parse_transport(prefix: &str, obj: &Map<String, Value>) -> Result<McpTransport, McpConfigError> {
    let t_field = format!("{prefix}.type");
    match obj.get("type") {
        Some(Value::String(s)) => {
            let low = s.trim().to_ascii_lowercase();
            match low.as_str() {
                "stdio" | "local" => Ok(McpTransport::Stdio),
                "http" | "streamablehttp" | "streamable_http" | "remote" => Ok(McpTransport::Http),
                "sse" => Err(field_err(
                    t_field,
                    "sse transport is deprecated (legacy HTTP+SSE deprecated since 2025-03-26); use type http",
                )),
                _ => Err(field_err(
                    t_field,
                    format!("unsupported transport type '{low}'; expected stdio, http, local or remote"),
                )),
            }
        }
        Some(Value::Null) | None => {
            if obj.contains_key("command") {
                Ok(McpTransport::Stdio)
            } else if obj.contains_key("url") {
                Ok(McpTransport::Http)
            } else {
                Err(field_err(
                    t_field,
                    "cannot infer transport: provide command (stdio) or url (http)",
                ))
            }
        }
        Some(_) => Err(field_err(t_field, "expected string transport type")),
    }
}

fn parse_command_and_args(
    prefix: &str,
    obj: &Map<String, Value>,
    transport: McpTransport,
) -> Result<(Option<String>, Vec<String>), McpConfigError> {
    let mut args: Vec<String> = Vec::new();
    if let Some(v) = obj.get("args") {
        if !v.is_null() {
            let arr = v
                .as_array()
                .ok_or_else(|| field_err(format!("{prefix}.args"), "expected string array"))?;
            for (i, item) in arr.iter().enumerate() {
                match item.as_str() {
                    Some(s) => args.push(s.to_string()),
                    None => {
                        return Err(field_err(
                            format!("{prefix}.args[{i}]"),
                            "argument must be a string",
                        ));
                    }
                }
            }
        }
    }

    let mut command: Option<String> = None;
    let mut pre_args: Vec<String> = Vec::new();
    match obj.get("command") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err(field_err(
                    format!("{prefix}.command"),
                    "command must be a non-empty string",
                ));
            }
            command = Some(trimmed.to_string());
        }
        Some(Value::Array(items)) => {
            if items.is_empty() {
                return Err(field_err(
                    format!("{prefix}.command"),
                    "command array must be non-empty",
                ));
            }
            let head = items[0]
                .as_str()
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .ok_or_else(|| {
                    field_err(
                        format!("{prefix}.command[0]"),
                        "first element must be a non-empty string command",
                    )
                })?;
            for (i, item) in items.iter().enumerate().skip(1) {
                let s = item.as_str().ok_or_else(|| {
                    field_err(
                        format!("{prefix}.command[{i}]"),
                        "command array argument must be a string",
                    )
                })?;
                pre_args.push(s.to_string());
            }
            pre_args.extend(args);
            args = pre_args;
            command = Some(head.to_string());
        }
        Some(_) => {
            return Err(field_err(
                format!("{prefix}.command"),
                "expected string or non-empty string array",
            ));
        }
    }

    if transport == McpTransport::Stdio && command.is_none() {
        return Err(field_err(
            format!("{prefix}.command"),
            "command is required for stdio/local server",
        ));
    }
    Ok((command, args))
}

fn parse_env(
    prefix: &str,
    obj: &Map<String, Value>,
) -> Result<BTreeMap<String, String>, McpConfigError> {
    let (src_key, val) = if obj.contains_key("env") {
        ("env", obj.get("env"))
    } else {
        ("environment", obj.get("environment"))
    };
    let mut out = BTreeMap::new();
    match val {
        None | Some(Value::Null) => return Ok(out),
        Some(Value::Object(map)) => {
            for (k, v) in map {
                let key_field = format!("{prefix}.{src_key}.{k}");
                if k.is_empty() {
                    return Err(field_err(key_field, "env variable name must be non-empty"));
                }
                match v {
                    Value::String(s) => {
                        out.insert(k.clone(), s.clone());
                    }
                    Value::Number(n) => {
                        out.insert(k.clone(), n.to_string());
                    }
                    _ => {
                        return Err(field_err(
                            key_field,
                            "env value must be a string or number (not bool, null, object or array)",
                        ));
                    }
                }
            }
        }
        Some(_) => {
            return Err(field_err(
                format!("{prefix}.{src_key}"),
                "expected object map of environment variables",
            ));
        }
    }
    Ok(out)
}

fn parse_headers(
    prefix: &str,
    obj: &Map<String, Value>,
) -> Result<BTreeMap<String, String>, McpConfigError> {
    let mut out = BTreeMap::new();
    match obj.get("headers") {
        None | Some(Value::Null) => return Ok(out),
        Some(Value::Object(map)) => {
            for (k, v) in map {
                match v.as_str() {
                    Some(s) => {
                        out.insert(k.clone(), s.to_string());
                    }
                    None => {
                        return Err(field_err(
                            format!("{prefix}.headers.{k}"),
                            "header value must be a string",
                        ));
                    }
                }
            }
        }
        Some(_) => {
            return Err(field_err(
                format!("{prefix}.headers"),
                "expected object map of HTTP headers",
            ));
        }
    }
    Ok(out)
}

fn parse_url(
    prefix: &str,
    obj: &Map<String, Value>,
    transport: McpTransport,
) -> Result<Option<String>, McpConfigError> {
    let raw = opt_string(prefix, "url", obj.get("url"))?;
    let trimmed = raw
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if transport == McpTransport::Http {
        let Some(u) = &trimmed else {
            return Err(field_err(
                format!("{prefix}.url"),
                "url is required for http/remote server",
            ));
        };
        let ok_scheme = u.starts_with("https://") || u.starts_with("http://");
        let rest = u.split_once("://").map(|(_, r)| r).unwrap_or("");
        if !ok_scheme || rest.is_empty() || u.chars().any(char::is_whitespace) {
            return Err(field_err(
                format!("{prefix}.url"),
                "url must be a valid http:// or https:// URL",
            ));
        }
    }
    Ok(trimmed)
}

fn parse_enabled(prefix: &str, obj: &Map<String, Value>) -> Result<bool, McpConfigError> {
    if let Some(v) = obj.get("enabled") {
        if !v.is_null() {
            return v
                .as_bool()
                .ok_or_else(|| field_err(format!("{prefix}.enabled"), "expected boolean enabled"));
        }
    }
    if let Some(v) = obj.get("disabled") {
        if !v.is_null() {
            return v.as_bool().map(|b| !b).ok_or_else(|| {
                field_err(format!("{prefix}.disabled"), "expected boolean disabled")
            });
        }
    }
    // Explicit `enabled` default is false on import so importing never spawns processes.
    Ok(false)
}

fn parse_timeout(
    prefix: &str,
    obj: &Map<String, Value>,
    wrapper_timeout: Option<u64>,
) -> Result<Option<u64>, McpConfigError> {
    let f = format!("{prefix}.timeout");
    match obj.get("timeout") {
        None | Some(Value::Null) => Ok(wrapper_timeout),
        Some(Value::Number(n)) => {
            let val = positive_u64(&Value::Number(n.clone())).ok_or_else(|| {
                field_err(
                    f.clone(),
                    "timeout must be a positive integer number of milliseconds",
                )
            })?;
            Ok(Some(val))
        }
        Some(Value::Object(m)) => {
            if let Some(exec) = m.get("execution") {
                return positive_u64(exec).map(Some).ok_or_else(|| {
                    field_err(f, "timeout.execution must be a positive integer (ms)")
                });
            }
            Ok(wrapper_timeout)
        }
        Some(_) => Err(field_err(f, "expected positive integer or timeout object")),
    }
}

pub(super) fn parse_entry(
    prefix: &str,
    raw_name: &str,
    obj: &Map<String, Value>,
    wrapper_timeout: Option<u64>,
) -> Result<McpServerDraft, McpConfigError> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Err(field_err(
            prefix.to_string(),
            "server name must be non-empty",
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(field_err(
            prefix.to_string(),
            "server name must not contain control characters",
        ));
    }
    check_input_prompts(prefix, obj)?;
    let transport = parse_transport(prefix, obj)?;
    let (command, args) = parse_command_and_args(prefix, obj, transport)?;
    let cwd = opt_string(prefix, "cwd", obj.get("cwd"))?;
    let env = parse_env(prefix, obj)?;
    let url = parse_url(prefix, obj, transport)?;
    let headers = parse_headers(prefix, obj)?;
    let enabled = parse_enabled(prefix, obj)?;
    let timeout_ms = parse_timeout(prefix, obj, wrapper_timeout)?;
    let protocol = match opt_string(prefix, "protocol", obj.get("protocol"))? {
        None => "auto".to_string(),
        Some(s) => {
            if !matches!(s.as_str(), "auto" | "legacy" | "2026-07-28") {
                return Err(field_err(
                    format!("{prefix}.protocol"),
                    "expected one of auto, legacy, 2026-07-28",
                ));
            }
            s
        }
    };
    let (auth_mode, oauth_config) = parse_oauth(prefix, obj)?;

    Ok(McpServerDraft {
        name: name.to_string(),
        transport,
        command,
        args,
        cwd,
        env,
        url,
        headers,
        enabled,
        auth_mode,
        oauth_config,
        protocol,
        timeout_ms,
    })
}

pub(super) fn parse_map_entries(
    root_label: &str,
    map: &Map<String, Value>,
    wrapper_timeout: Option<u64>,
) -> Result<Vec<McpServerDraft>, McpConfigError> {
    let mut out = Vec::with_capacity(map.len());
    for (name, v) in map {
        let prefix = format!("{root_label}.{name}");
        let obj = v
            .as_object()
            .ok_or_else(|| field_err(prefix.clone(), "server entry must be a JSON object"))?;
        out.push(parse_entry(&prefix, name, obj, wrapper_timeout)?);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.args.cmp(&b.args)));
    Ok(out)
}

pub(super) fn positive_u64(val: &Value) -> Option<u64> {
    val.as_u64().filter(|n| *n > 0)
}

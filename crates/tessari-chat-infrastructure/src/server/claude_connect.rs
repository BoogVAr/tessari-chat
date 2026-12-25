//! Claude Code `settings.json` connector with sidecar backup and Disconnect rollback.

use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde_json::Value;

use super::error::{ServerError, ServerResult};
use super::integrations_backup::{
    read_object_for_connect, read_sidecar, redo, remove_file_if_present, sidecar_path, undo,
    write_file_atomically, write_sidecar,
};

pub const CLAUDE_MODEL_KEYS: [&str; 4] = [
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
];

pub const CLAUDE_PROVIDER_SWITCHES: [&str; 3] = [
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

pub fn output_cap(context_window: u64) -> u64 {
    context_window.div_euclid(4).min(8192)
}

fn config_dir_from(home: &Path, value: Option<&str>) -> Option<PathBuf> {
    let value = value.map(str::trim).filter(|v| !v.is_empty())?;
    if value == "~" {
        return Some(home.to_path_buf());
    }
    if let Some(rest) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\"))
    {
        return Some(home.join(rest));
    }
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

pub fn claude_config_dir(home: &Path, env_value: Option<&str>) -> PathBuf {
    config_dir_from(home, env_value).unwrap_or_else(|| home.join(".claude"))
}

fn settings_path(claude_dir: &Path) -> PathBuf {
    claude_dir.join("settings.json")
}

fn env_path(key: &str) -> Vec<String> {
    vec!["env".to_string(), key.to_string()]
}

fn claude_model_paths() -> Vec<Vec<String>> {
    let mut paths: Vec<Vec<String>> = CLAUDE_MODEL_KEYS.iter().map(|k| env_path(k)).collect();
    paths.push(vec!["model".to_string()]);
    paths
}

fn claude_writes(
    bare_url: &str,
    model: Option<&str>,
    api_key: Option<&str>,
    context_window: Option<u64>,
) -> Vec<(Vec<String>, Value)> {
    let token = api_key.filter(|k| !k.is_empty()).unwrap_or("tessari");
    let mut writes = vec![
        (
            env_path("ANTHROPIC_BASE_URL"),
            Value::String(bare_url.trim_end_matches('/').to_string()),
        ),
        (
            env_path("ANTHROPIC_AUTH_TOKEN"),
            Value::String(token.to_string()),
        ),
    ];
    for switch in CLAUDE_PROVIDER_SWITCHES {
        writes.push((env_path(switch), Value::String(String::new())));
    }
    writes.push((
        env_path("CLAUDE_CODE_DISABLE_TERMINAL_TITLE"),
        Value::String("1".to_string()),
    ));
    if let Some(window) = context_window.filter(|w| *w > 0) {
        writes.push((
            env_path("CLAUDE_CODE_MAX_CONTEXT_TOKENS"),
            Value::String(window.to_string()),
        ));
        writes.push((
            env_path("CLAUDE_CODE_MAX_OUTPUT_TOKENS"),
            Value::String(output_cap(window).to_string()),
        ));
    }
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        for key in CLAUDE_MODEL_KEYS {
            writes.push((env_path(key), Value::String(m.to_string())));
        }
        writes.push((vec!["model".to_string()], Value::String(m.to_string())));
    }
    writes
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
        || IpAddr::from_str(host)
            .map(|ip| ip.is_loopback() || ip.is_unspecified())
            .unwrap_or(false)
}

fn is_loopback_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    if let Some(v6) = authority.strip_prefix('[') {
        let host = v6.split(']').next().unwrap_or("");
        return is_loopback_host(host);
    }
    let host = authority.split(':').next().unwrap_or("");
    is_loopback_host(host)
}

pub fn claude_connect(
    claude_dir: &Path,
    bare_url: &str,
    model: Option<&str>,
    api_key: Option<&str>,
    context_window: Option<u64>,
    allow_foreign_override: bool,
) -> ServerResult<()> {
    let path = settings_path(claude_dir);
    let (mut root, file_existed_now) = read_object_for_connect(&path)?;
    let bare_clean = bare_url.trim_end_matches('/');

    let existing_url = super::integrations_backup::get_at(&root, &env_path("ANTHROPIC_BASE_URL"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !existing_url.is_empty()
        && existing_url != bare_clean
        && !is_loopback_url(existing_url)
        && !allow_foreign_override
    {
        return Err(ServerError::Conflict(format!(
            "Claude Code ANTHROPIC_BASE_URL already points to non-local URL '{existing_url}'"
        )));
    }

    let previous = read_sidecar(&path);
    let backup = redo(
        &mut root,
        previous,
        file_existed_now,
        claude_writes(bare_clean, model, api_key, context_window),
        &claude_model_paths(),
    );

    // Sidecar is persisted BEFORE modifying settings.json so Disconnect can always roll back.
    write_sidecar(&path, &backup)?;
    let text = serde_json::to_string_pretty(&root)
        .map_err(|e| ServerError::Integration(format!("settings serialize failed: {e}")))?;
    write_file_atomically(&path, format!("{text}\n").as_bytes())
}

pub fn claude_disconnect(claude_dir: &Path) -> ServerResult<bool> {
    let path = settings_path(claude_dir);
    let Some(backup) = read_sidecar(&path) else {
        // Safety default: without our sidecar we never guess which keys were ours.
        return Ok(false);
    };
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            remove_file_if_present(&sidecar_path(&path))?;
            return Ok(true);
        }
        Err(e) => {
            return Err(ServerError::Integration(format!(
                "cannot read {} on disconnect: {e}",
                path.display()
            )));
        }
    };
    let mut root: Value = serde_json::from_str(&text).map_err(|e| {
        ServerError::Conflict(format!(
            "settings.json changed to invalid JSON on disk: {e}"
        ))
    })?;
    if !root.is_object() {
        return Err(ServerError::Conflict(
            "settings.json is no longer a JSON object; refusing to overwrite".to_string(),
        ));
    }
    let remove_file = undo(&mut root, &backup);
    if remove_file {
        remove_file_if_present(&path)?;
    } else {
        let out = serde_json::to_string_pretty(&root)
            .map_err(|e| ServerError::Integration(format!("settings serialize failed: {e}")))?;
        write_file_atomically(&path, format!("{out}\n").as_bytes())?;
    }
    remove_file_if_present(&sidecar_path(&path))?;
    Ok(true)
}

pub fn claude_is_connected(claude_dir: &Path) -> bool {
    let path = settings_path(claude_dir);
    sidecar_path(&path).is_file() && path.is_file()
}

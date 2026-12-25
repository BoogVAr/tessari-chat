//! Codex CLI separate `<profile>.config.toml` connector (never touches base config.toml).

use std::fs;
use std::path::{Path, PathBuf};

use super::error::{ServerError, ServerResult};
use super::integrations_backup::write_file_atomically;

const PROFILE_FILE: &str = "tessari-chat.config.toml";
const PROVIDER_ID: &str = "tessari-chat";
const API_KEY_ENV: &str = "TESSARI_CHAT_API_KEY";
pub const OWNER_PREFIX: &str = "# Managed by Tessari Chat";

pub fn codex_home(home: &Path, env_value: Option<&str>) -> PathBuf {
    let Some(v) = env_value.map(str::trim).filter(|v| !v.is_empty()) else {
        return home.join(".codex");
    };
    if v == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = v.strip_prefix("~/") {
        return home.join(rest);
    }
    let p = PathBuf::from(v);
    if p.is_absolute() {
        p
    } else {
        home.join(".codex")
    }
}

fn profile_path(codex_dir: &Path) -> PathBuf {
    codex_dir.join(PROFILE_FILE)
}

fn toml_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' => {
                out.push_str(&format!("\\u{:04X}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn render_profile(
    base_url: &str,
    model: &str,
    keyed: bool,
    context_window: Option<u64>,
) -> String {
    let mut out = format!(
        "{OWNER_PREFIX}: `codex --profile tessari-chat` runs Codex on your Tessari Chat models.\n\
         # Tessari Chat rewrites this profile on connect and deletes it on Disconnect.\n"
    );
    out.push_str(&format!("model = {}\n", toml_string(model)));
    out.push_str(&format!("model_provider = \"{PROVIDER_ID}\"\n"));
    if let Some(ctx) = context_window.filter(|c| *c > 0) {
        let auto_compact = ctx.saturating_mul(3) / 4;
        out.push_str(&format!("model_context_window = {ctx}\n"));
        out.push_str(&format!(
            "model_auto_compact_token_limit = {auto_compact}\n"
        ));
    }
    out.push('\n');
    out.push_str(&format!("[model_providers.{PROVIDER_ID}]\n"));
    out.push_str("name = \"Tessari Chat\"\n");
    out.push_str(&format!("base_url = {}\n", toml_string(base_url)));
    if keyed {
        out.push_str(&format!("env_key = \"{API_KEY_ENV}\"\n"));
    }
    out
}

fn read_optional(path: &Path) -> ServerResult<Option<String>> {
    match fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(ServerError::Integration(format!(
            "cannot read {}: {e}",
            path.display()
        ))),
    }
}

pub fn codex_connect(
    codex_dir: &Path,
    model: &str,
    base_url: &str,
    api_key: Option<&str>,
    context_window: Option<u64>,
) -> ServerResult<()> {
    let keyed = api_key.filter(|k| !k.is_empty()).is_some();
    let text = render_profile(base_url, model, keyed, context_window);
    toml::from_str::<toml::Value>(&text).map_err(|e| {
        ServerError::Integration(format!("refusing to write invalid Codex profile TOML: {e}"))
    })?;
    let path = profile_path(codex_dir);
    if let Some(existing) = read_optional(&path)? {
        if !existing.starts_with(OWNER_PREFIX) {
            return Err(ServerError::Conflict(format!(
                "Codex profile {} exists and is not managed by Tessari Chat",
                path.display()
            )));
        }
    }
    write_file_atomically(&path, text.as_bytes())
}

pub fn codex_disconnect(codex_dir: &Path) -> ServerResult<bool> {
    let path = profile_path(codex_dir);
    match read_optional(&path)? {
        None => Ok(false),
        Some(text) if text.starts_with(OWNER_PREFIX) => {
            fs::remove_file(&path).map_err(|e| {
                ServerError::Integration(format!("cannot remove {}: {e}", path.display()))
            })?;
            Ok(true)
        }
        Some(_) => Err(ServerError::Conflict(format!(
            "refusing to delete Codex profile {} not owned by Tessari Chat",
            path.display()
        ))),
    }
}

pub fn codex_is_connected(codex_dir: &Path) -> bool {
    read_optional(&profile_path(codex_dir))
        .ok()
        .flatten()
        .map(|t| t.starts_with(OWNER_PREFIX))
        .unwrap_or(false)
}

//! Raw plugin.json serde model, name rules and contained relative paths.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

/// Subset of plugin.json read by Tessari Chat (unknown fields ignored).
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct RawManifest {
    /// Manifest plugin name (namespace).
    #[serde(default)]
    pub name: Option<String>,
    /// Version string.
    #[serde(default)]
    pub version: Option<String>,
    /// Description string.
    #[serde(default)]
    pub description: Option<String>,
    /// Whether plugin starts enabled on first install when user has no saved choice.
    #[serde(default, rename = "defaultEnabled")]
    pub default_enabled: Option<bool>,
    /// Optional skills path(s) (adds to default `skills/`).
    #[serde(default)]
    pub skills: Option<Value>,
    /// Optional commands path(s) or map (replaces default `commands/` when set).
    #[serde(default)]
    pub commands: Option<Value>,
    /// Additional inline `mcpServers` merged with `.mcp.json`.
    #[serde(default, rename = "mcpServers")]
    pub mcp_servers: Option<Value>,
    /// Inline hooks map or `./hooks.json` path merged with `hooks/hooks.json`.
    #[serde(default)]
    pub hooks: Option<Value>,
    /// Additive declarative hook rules (`hooks/tessari-hooks.json` is auto-loaded too).
    #[serde(default, rename = "tessariHooks")]
    pub tessari_hooks: Option<Value>,
}

impl RawManifest {
    fn overlay(self, higher: RawManifest) -> RawManifest {
        RawManifest {
            name: higher.name.or(self.name),
            version: higher.version.or(self.version),
            description: higher.description.or(self.description),
            default_enabled: higher.default_enabled.or(self.default_enabled),
            skills: higher.skills.or(self.skills),
            commands: higher.commands.or(self.commands),
            mcp_servers: higher.mcp_servers.or(self.mcp_servers),
            hooks: higher.hooks.or(self.hooks),
            tessari_hooks: higher.tessari_hooks.or(self.tessari_hooks),
        }
    }
}

/// Validates a plugin namespace name: 1..=64 chars, `[A-Za-z0-9]` start and `[A-Za-z0-9._-]` rest.
pub fn validate_plugin_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.chars().count() > 64 {
        return Err(format!(
            "plugin name length must be 1..=64 chars, got {}",
            name.chars().count()
        ));
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap_or('_');
    if !first.is_ascii_alphanumeric() {
        return Err(format!(
            "plugin name must start with ASCII letter or digit: {name}"
        ));
    }
    for ch in chars {
        if !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-')) {
            return Err(format!(
                "plugin name has forbidden character {ch:?} in {name}"
            ));
        }
    }
    Ok(())
}

/// Produces a safe fallback plugin name from a directory name when manifest has none.
pub(crate) fn fallback_plugin_name(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let candidate: String = trimmed.chars().take(64).collect();
    if validate_plugin_name(&candidate).is_ok() {
        candidate
    } else {
        "plugin".to_string()
    }
}

/// Resolves a manifest relative path (`./...` prefix; `"."` allowed when `allow_dot_root`)
/// and enforces canonical containment inside `root` (symlink escapes rejected too).
pub fn resolve_plugin_rel(root: &Path, rel: &str, allow_dot_root: bool) -> Result<PathBuf, String> {
    let canon_root = root
        .canonicalize()
        .map_err(|e| format!("canonicalize plugin root: {e}"))?;
    let rel = rel.trim();
    let joined = if rel == "." {
        if !allow_dot_root {
            return Err("plugin path . is not allowed here".to_string());
        }
        canon_root.clone()
    } else {
        if !rel.starts_with("./") {
            return Err(format!("plugin path must start with ./ (got {rel:?})"));
        }
        let sub = &rel[2..];
        if sub.is_empty() || sub.split('/').any(|part| part == ".." || part.is_empty()) {
            return Err(format!("plugin path has invalid segments: {rel:?}"));
        }
        canon_root.join(sub)
    };
    if joined.exists() {
        let real = joined
            .canonicalize()
            .map_err(|e| format!("canonicalize path {rel:?}: {e}"))?;
        if !real.starts_with(&canon_root) {
            return Err(format!("plugin path escapes plugin root: {rel:?}"));
        }
        Ok(real)
    } else {
        if !joined.starts_with(&canon_root) {
            return Err(format!("plugin path escapes plugin root: {rel:?}"));
        }
        Ok(joined)
    }
}

fn read_one(path: &Path) -> Result<Option<RawManifest>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_str::<RawManifest>(&text)
        .map(Some)
        .map_err(|e| format!("{} is invalid JSON: {e}", path.display()))
}

/// Reads `.claude-plugin/plugin.json` and optional `.tessari-plugin/plugin.json` overlay.
pub(crate) fn read_raw_manifest(root: &Path) -> Result<(Option<RawManifest>, Vec<String>), String> {
    let claude = read_one(&root.join(".claude-plugin").join("plugin.json"))?;
    let tessari = read_one(&root.join(".tessari-plugin").join("plugin.json"))?;
    let merged = match (claude, tessari) {
        (Some(base), Some(top)) => Some(base.overlay(top)),
        (Some(base), None) => Some(base),
        (None, Some(top)) => Some(top),
        (None, None) => None,
    };
    Ok((merged, Vec::new()))
}

pub(crate) fn strings_from_value(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(arr) => arr
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

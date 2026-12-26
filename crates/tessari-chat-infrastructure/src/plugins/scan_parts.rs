//! Per-item skill and command scanning helpers (contained inside plugin root).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use super::command_files::{parse_command_markdown, relative_command_name};
use super::layout::{ScannedCommand, ScannedPluginSkill};
use crate::skills::{parse_skill_md, scan_skills_dir};

pub(crate) fn push_skill_dir(
    canon_root: &Path,
    plugin_name: &str,
    dir: &Path,
    out: &mut Vec<ScannedPluginSkill>,
    seen: &mut BTreeSet<String>,
) {
    let Ok(real_dir) = dir.canonicalize() else {
        return;
    };
    if !real_dir.starts_with(canon_root) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(real_dir.join("SKILL.md")) else {
        return;
    };
    let meta = parse_skill_md(&text);
    let local_name = if meta.name.trim().is_empty() {
        real_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "skill".to_string())
    } else {
        meta.name
    };
    if local_name.contains(':') || local_name.trim().is_empty() {
        return;
    }
    if seen.insert(local_name.clone()) {
        out.push(ScannedPluginSkill {
            name: format!("{plugin_name}:{local_name}"),
            local_name,
            description: meta.description,
            folder: real_dir.to_string_lossy().into_owned(),
        });
    }
}

pub(crate) fn scan_skills_container(
    canon_root: &Path,
    plugin_name: &str,
    container: &Path,
    out: &mut Vec<ScannedPluginSkill>,
    seen: &mut BTreeSet<String>,
) {
    let mut found = scan_skills_dir(container);
    found.sort_by(|a, b| a.path.cmp(&b.path));
    for f in found {
        let p = Path::new(&f.path);
        push_skill_dir(canon_root, plugin_name, p, out, seen);
    }
}

pub(crate) fn push_command_file(
    base: &Path,
    plugin_name: &str,
    file: &Path,
    out: &mut Vec<ScannedCommand>,
    seen: &mut BTreeSet<String>,
) {
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    let local_name = relative_command_name(base, file);
    push_command_parts(plugin_name, local_name, None, None, &text, out, seen);
}

pub(crate) fn push_command_parts(
    plugin_name: &str,
    local_name: String,
    override_desc: Option<&str>,
    override_hint: Option<&str>,
    text: &str,
    out: &mut Vec<ScannedCommand>,
    seen: &mut BTreeSet<String>,
) {
    if local_name.trim().is_empty() {
        return;
    }
    let (mut desc, mut hint, body) = parse_command_markdown(text, &local_name);
    if let Some(d) = override_desc.filter(|s| !s.trim().is_empty()) {
        desc = d.to_string();
    }
    if let Some(h) = override_hint.filter(|s| !s.trim().is_empty()) {
        hint = Some(h.to_string());
    }
    if seen.insert(local_name.clone()) {
        out.push(ScannedCommand {
            name: format!("{plugin_name}:{local_name}"),
            local_name,
            description: desc,
            argument_hint: hint,
            body,
        });
    }
}

pub(crate) fn merge_mcp_map(
    target: &mut BTreeMap<String, Value>,
    src: &serde_json::Map<String, Value>,
    warnings: &mut Vec<String>,
) {
    for (k, v) in src {
        if v.is_object() {
            target.insert(k.clone(), v.clone());
        } else {
            warnings.push(format!(
                "mcpServers entry {k} skipped (expected server object)"
            ));
        }
    }
}

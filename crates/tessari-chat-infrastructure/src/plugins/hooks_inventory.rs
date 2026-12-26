//! Command-hook declaration inventory (`hooks/hooks.json` + manifest `hooks`).

use std::path::Path;

use serde_json::{Map, Value};

use super::manifest::resolve_plugin_rel;

fn merge_hooks_value(target: &mut Map<String, Value>, src: &Value) {
    let map = src.get("hooks").unwrap_or(src);
    if let Some(obj) = map.as_object() {
        for (k, v) in obj {
            target.insert(k.clone(), v.clone());
        }
    }
}

/// Reads command entries from `hooks/hooks.json` and manifest `hooks` (contained paths).
pub(crate) fn collect_command_hooks(
    root: &Path,
    manifest_hooks: Option<&Value>,
) -> (Vec<(String, String)>, Value) {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut raw_merged = Map::new();
    let file = root.join("hooks").join("hooks.json");
    if file.is_file() {
        if let Ok(text) = std::fs::read_to_string(&file) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                merge_hooks_value(&mut raw_merged, &v);
            }
        }
    }
    if let Some(h) = manifest_hooks {
        if let Some(rel) = h.as_str() {
            if let Ok(p) = resolve_plugin_rel(root, rel, false) {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        merge_hooks_value(&mut raw_merged, &v);
                    }
                }
            }
        } else {
            merge_hooks_value(&mut raw_merged, h);
        }
    }
    for (ev, groups) in &raw_merged {
        let Some(groups_arr) = groups.as_array() else {
            continue;
        };
        let mut counter = 0usize;
        for group in groups_arr {
            if let Some(hs) = group.get("hooks").and_then(Value::as_array) {
                for h in hs {
                    if h.get("type").and_then(Value::as_str) == Some("command") {
                        let key = format!("{ev}#{counter}");
                        counter = counter.saturating_add(1);
                        let cmd = h
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        out.push((key, cmd.chars().take(120).collect()));
                    }
                }
            }
        }
    }
    (out, Value::Object(raw_merged))
}

//! Active plugin component sync: `<plugin>:<skill>` skills registry and `<plugin>:<server>` MCP lifecycle.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;
use tessari_chat_infrastructure::plugins::{
    expand_plugin_vars, parse_plugin_dir, render_command_body,
};
use tessari_chat_storage::mcp_servers::McpServersService;
use tessari_chat_storage::plugins::PluginsService;
use tessari_chat_storage::settings::SettingsService;
use tessari_chat_storage::skills::{ScannedSkill, SkillSource, SkillsService};
use tessari_chat_types::{McpServerDraft, McpTransport};
use tessari_chat_ui::plugin_state::PluginOverviewData;

use crate::mcp_manager::{McpHealthState, McpManager};
use crate::plugin_fs::safe_folder_slug;
use crate::plugin_overview::build_overview;

/// Settings key mapping `plugin_id -> (mcp_server_key -> mcp_row_id)` for plugin-owned MCP rows.
pub(crate) const MCP_LINKS_KEY: &str = "plugins.mcp_links";

/// Syncs enabled non-archived plugin skills into `SkillsService` as `<plugin>:<skill>` only.
pub(crate) async fn sync_plugin_skills(
    svc: &PluginsService,
    skills: &SkillsService,
) -> Result<(), String> {
    let rows = svc.list().await.map_err(|e| e.to_string())?;
    let mut by_name: BTreeMap<String, ScannedSkill> = BTreeMap::new();
    for row in rows {
        if !row.enabled {
            continue;
        }
        if let Ok(parsed) = parse_plugin_dir(Path::new(&row.plugin_dir)) {
            for s in &parsed.skills {
                by_name
                    .entry(s.name.to_lowercase())
                    .or_insert_with(|| ScannedSkill {
                        name: s.name.clone(),
                        description: s.description.clone(),
                        path: s.folder.clone(),
                    });
            }
        }
    }
    let scanned: Vec<ScannedSkill> = by_name.into_values().collect();
    skills
        .sync_source(SkillSource::Plugin, scanned)
        .await
        .map_err(|e| e.to_string())
}

fn expand_value(v: &Value, root: &str, data_dir: &str) -> Value {
    match v {
        Value::String(s) => Value::String(expand_plugin_vars(s, root, data_dir)),
        Value::Array(a) => {
            Value::Array(a.iter().map(|x| expand_value(x, root, data_dir)).collect())
        }
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, val)| (k.clone(), expand_value(val, root, data_dir)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn string_map(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, val)| val.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// Maps a plugin `.mcp.json`/manifest server value into an `McpServerDraft` with vars expanded.
pub(crate) fn mcp_draft_from_value(
    server_name: &str,
    raw: &Value,
    plugin_root: &str,
    data_dir: &str,
) -> Option<McpServerDraft> {
    let obj = raw.as_object()?;
    if obj.get("disabled").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let expanded = expand_value(raw, plugin_root, data_dir);
    let name: String = server_name.chars().take(128).collect();
    if let Some(command) = expanded
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        let cwd = expanded
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_string);
        return Some(McpServerDraft {
            name,
            transport: McpTransport::Stdio,
            command: Some(command.to_string()),
            args: string_list(expanded.get("args")),
            env: string_map(expanded.get("env")),
            cwd,
            enabled: true,
            ..Default::default()
        });
    }
    if let Some(url) = expanded
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
    {
        return Some(McpServerDraft {
            name,
            transport: McpTransport::Http,
            url: Some(url.to_string()),
            headers: string_map(expanded.get("headers")),
            enabled: true,
            ..Default::default()
        });
    }
    None
}

fn drafts_match(a: &McpServerDraft, b: &McpServerDraft) -> bool {
    a.transport == b.transport
        && a.command == b.command
        && a.args == b.args
        && a.cwd == b.cwd
        && a.env == b.env
        && a.url == b.url
        && a.headers == b.headers
}

async fn drop_linked_rows(mgr: &McpManager, row_ids: impl Iterator<Item = String>) {
    for id in row_ids {
        let _ = mgr.remove_server(&id).await;
    }
}

/// Reconciles plugin-owned MCP rows and live sessions for enabled, non-review-pending plugins.
pub(crate) async fn reconcile_plugin_mcp(
    svc: &PluginsService,
    mcp_svc: &McpServersService,
    settings: &SettingsService,
    mgr: &McpManager,
    plugins_root: &Path,
) -> Result<(), String> {
    let mut links: BTreeMap<String, BTreeMap<String, String>> = settings
        .get(MCP_LINKS_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let original_links = links.clone();
    let rows = svc.list().await.map_err(|e| e.to_string())?;
    let plugin_ids: BTreeSet<String> = rows.iter().map(|r| r.id.clone()).collect();

    let stale_plugins: Vec<String> = links
        .keys()
        .filter(|pid| !plugin_ids.contains(*pid))
        .cloned()
        .collect();
    for pid in stale_plugins {
        if let Some(m) = links.remove(&pid) {
            drop_linked_rows(mgr, m.into_values()).await;
        }
    }

    for row in rows {
        let mut map = links.get(&row.id).cloned().unwrap_or_default();
        let active = row.enabled && !row.pending_capability_review;
        let plugin_root_s = row.plugin_dir.clone();
        let data_dir_buf = plugin_data_dir_from_root(plugins_root, &row.id);
        let data_dir = data_dir_buf.to_string_lossy().to_string();
        let mut desired: BTreeMap<String, McpServerDraft> = BTreeMap::new();
        if active {
            if let Ok(parsed) = parse_plugin_dir(Path::new(&row.plugin_dir)) {
                for (server_key, raw) in &parsed.mcp_servers {
                    if row.disabled_mcp_keys.contains(server_key) {
                        continue;
                    }
                    let full_name = format!("{}:{}", parsed.name, server_key);
                    if let Some(draft) =
                        mcp_draft_from_value(&full_name, raw, &plugin_root_s, &data_dir)
                    {
                        desired.insert(server_key.clone(), draft);
                    }
                }
            }
        }

        let stale_keys: Vec<String> = map
            .keys()
            .filter(|k| !desired.contains_key(*k))
            .cloned()
            .collect();
        for k in stale_keys {
            if let Some(row_id) = map.remove(&k) {
                let _ = mgr.remove_server(&row_id).await;
            }
        }

        let mut owned_ids: BTreeSet<String> =
            links.values().flat_map(|m| m.values().cloned()).collect();
        owned_ids.extend(map.values().cloned());
        let all_rows = mcp_svc.list().await.unwrap_or_default();
        if !desired.is_empty() {
            std::fs::create_dir_all(&data_dir_buf)
                .map_err(|e| format!("create plugin data dir: {e}"))?;
        }
        if !desired.is_empty() {
            std::fs::create_dir_all(&data_dir_buf)
                .map_err(|e| format!("create plugin data dir: {e}"))?;
        }
        let mut mcp_error: Option<String> = None;
        let health = mgr.list_health();

        for (server_key, draft) in &desired {
            let existing_id = map
                .get(server_key)
                .cloned()
                .filter(|id| all_rows.iter().any(|r| r.id == *id));
            match existing_id {
                Some(row_id) => {
                    let rec = mcp_svc.get_record(&row_id).await.ok().flatten();
                    let changed = match &rec {
                        Some(r) => !drafts_match(&r.to_draft(), draft),
                        None => true,
                    };
                    if changed {
                        if let Err(e) = mcp_svc.update(&row_id, draft.clone()).await {
                            mcp_error = Some(format!("MCP server {server_key} update failed: {e}"));
                            continue;
                        }
                    }
                    let connected = health
                        .get(&row_id)
                        .map(|h| h.state == McpHealthState::Connected)
                        .unwrap_or(false);
                    if changed || !connected {
                        if let Err(e) = mgr.healthcheck(&row_id).await {
                            mcp_error =
                                Some(format!("MCP server {server_key} connect failed: {e}"));
                        }
                    }
                }
                None => {
                    let collision = all_rows
                        .iter()
                        .any(|r| r.name == draft.name && !owned_ids.contains(&r.id));
                    if collision {
                        mcp_error = Some(format!(
                            "MCP server name {} already exists outside this plugin; skipped",
                            draft.name
                        ));
                        continue;
                    }
                    match mcp_svc.create(draft.clone()).await {
                        Ok(created) => {
                            owned_ids.insert(created.id.clone());
                            map.insert(server_key.clone(), created.id.clone());
                            if let Err(e) = mgr.healthcheck(&created.id).await {
                                mcp_error =
                                    Some(format!("MCP server {server_key} connect failed: {e}"));
                            }
                        }
                        Err(e) => {
                            mcp_error = Some(format!("MCP server {server_key} create failed: {e}"));
                        }
                    }
                }
            }
        }

        if map.is_empty() {
            links.remove(&row.id);
        } else {
            links.insert(row.id.clone(), map);
        }

        match (&mcp_error, &row.last_error) {
            (Some(msg), _) => {
                let _ = svc.set_last_error(&row.id, Some(msg.clone())).await;
            }
            (None, Some(prev)) if prev.starts_with("MCP ") => {
                let _ = svc.set_last_error(&row.id, None).await;
            }
            _ => {}
        }
    }

    if links != original_links {
        settings
            .set(MCP_LINKS_KEY, &links)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub(crate) fn plugin_data_dir_from_root(plugins_root: &Path, plugin_id: &str) -> PathBuf {
    let slug = safe_folder_slug(plugin_id);
    plugins_root
        .join("data")
        .join(format!("{slug}-{}", fnv1a_hex(plugin_id)))
}

/// Full component sync (skills + MCP) followed by fresh overview with live skill flags.
pub(crate) async fn sync_plugin_components(
    svc: &PluginsService,
    skills: &SkillsService,
    settings: &SettingsService,
    mcp_svc: &McpServersService,
    mgr: &McpManager,
    plugins_root: &Path,
) -> Result<PluginOverviewData, String> {
    sync_plugin_skills(svc, skills).await?;
    reconcile_plugin_mcp(svc, mcp_svc, settings, mgr, plugins_root).await?;
    build_overview(svc, settings, plugins_root, Some(skills)).await
}

/// Chains a completed plugin/marketplace operation result into full component sync.
pub(crate) async fn after_plugin_op(
    svc: &PluginsService,
    skills: &SkillsService,
    settings: &SettingsService,
    mcp_svc: &McpServersService,
    mgr: &McpManager,
    plugins_root: &Path,
    op: Result<PluginOverviewData, String>,
) -> Result<PluginOverviewData, String> {
    op?;
    sync_plugin_components(svc, skills, settings, mcp_svc, mgr, plugins_root).await
}

/// Renders an active plugin command template expanded with `args`, or named refusal.
pub(crate) async fn render_active_command(
    svc: &PluginsService,
    plugins_root: &Path,
    name: &str,
    args: &str,
) -> Result<String, String> {
    let rows = svc.list().await.map_err(|e| e.to_string())?;
    let mut disabled_match = false;
    for row in rows {
        let Ok(parsed) = parse_plugin_dir(Path::new(&row.plugin_dir)) else {
            continue;
        };
        let found = parsed.commands.iter().find(|c| c.name == name);
        if let Some(cmd) = found {
            if !row.enabled {
                disabled_match = true;
                continue;
            }
            let data_dir = plugin_data_dir_from_root(plugins_root, &row.id);
            std::fs::create_dir_all(&data_dir)
                .map_err(|e| format!("create plugin data dir: {e}"))?;
            return Ok(render_command_body(
                &cmd.body,
                args,
                &row.plugin_dir,
                &data_dir.to_string_lossy(),
            ));
        }
    }
    if disabled_match {
        Err(format!("plugin command belongs to disabled plugin: {name}"))
    } else {
        Err(format!("unknown plugin command: {name}"))
    }
}

//! Pure per-tool enable/disable preferences for MCP servers, persisted in settings JSON store.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use tessari_chat_storage::settings::SettingsService;

pub const MCP_TOOL_PREFS_KEY: &str = "mcp.disabled_tools.v1";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolPrefs {
    #[serde(default)]
    pub disabled: BTreeMap<String, BTreeSet<String>>,
}

impl McpToolPrefs {
    pub fn is_disabled(&self, server_id: &str, tool_name: &str) -> bool {
        self.disabled
            .get(server_id)
            .map(|set| set.contains(tool_name))
            .unwrap_or(false)
    }

    pub fn disabled_for_server(&self, server_id: &str) -> BTreeSet<String> {
        self.disabled.get(server_id).cloned().unwrap_or_default()
    }

    pub fn set_tool_enabled(&mut self, server_id: &str, tool_name: &str, enabled: bool) {
        if enabled {
            if let Some(set) = self.disabled.get_mut(server_id) {
                set.remove(tool_name);
            }
            if self
                .disabled
                .get(server_id)
                .map(|s| s.is_empty())
                .unwrap_or(false)
            {
                self.disabled.remove(server_id);
            }
        } else {
            self.disabled
                .entry(server_id.to_string())
                .or_default()
                .insert(tool_name.to_string());
        }
    }

    pub fn set_all_tools(&mut self, server_id: &str, tools: &[String], enabled: bool) {
        if enabled {
            for t in tools {
                self.set_tool_enabled(server_id, t, true);
            }
        } else if !tools.is_empty() {
            self.disabled
                .entry(server_id.to_string())
                .or_default()
                .extend(tools.iter().cloned());
        }
    }
}

pub async fn load_tool_prefs(settings: &SettingsService) -> McpToolPrefs {
    settings
        .get::<McpToolPrefs>(MCP_TOOL_PREFS_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub async fn save_tool_prefs(
    settings: &SettingsService,
    prefs: &McpToolPrefs,
) -> Result<(), String> {
    settings
        .set(MCP_TOOL_PREFS_KEY, prefs)
        .await
        .map_err(|e| format!("failed to save MCP tool preferences: {e}"))
}

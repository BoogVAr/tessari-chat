//! Stored plugin registry row (TessariKV JSON value).

use serde::{Deserialize, Serialize};

/// Stored plugin registry row. `id` equals the plugin folder path so scans
/// and explicit installs upsert the same folder deterministically.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PluginEntity {
    /// Registry key (plugin folder path).
    pub id: String,
    /// Plugin manifest or folder name (namespace prefix).
    pub name: String,
    /// Human display name.
    pub display_name: String,
    /// One-line description.
    pub description: String,
    /// Manifest version (may be empty).
    pub version: String,
    /// Origin kind string (`managed_folder`, `git`, `external`, `marketplace`).
    pub origin: String,
    /// Plugin folder path (root containing `.claude-plugin` or `skills/`).
    pub plugin_dir: String,
    /// Git working tree root for `git pull` updates (None for non-git).
    pub git_root: Option<String>,
    /// Origin repository URL when cloned from git.
    pub repo_url: Option<String>,
    /// Whether plugin components are active.
    pub enabled: bool,
    /// Whether external command hooks are trusted to run.
    pub trust_command_hooks: bool,
    /// Whether capability fingerprint changed and awaits user review.
    pub pending_capability_review: bool,
    /// Detached from active list (Remove policy keeps files on disk).
    pub archived: bool,
    /// Disabled declarative rule ids (sorted, unique).
    pub disabled_hook_ids: Vec<String>,
    /// Disabled command-hook entry keys (sorted, unique).
    pub disabled_command_hook_keys: Vec<String>,
    /// Disabled plugin MCP server keys (sorted, unique).
    pub disabled_mcp_keys: Vec<String>,
    /// Last accepted capability fingerprint (SHA-256 hex).
    pub capability_fingerprint: String,
    /// Last load or sync error text, if any.
    pub last_error: Option<String>,
    /// First registration time (unix milliseconds).
    pub created_at_ms: u64,
    /// Last update time (unix milliseconds).
    pub updated_at_ms: u64,
}

impl Default for PluginEntity {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            display_name: String::new(),
            description: String::new(),
            version: String::new(),
            origin: "managed_folder".to_string(),
            plugin_dir: String::new(),
            git_root: None,
            repo_url: None,
            enabled: true,
            trust_command_hooks: false,
            pending_capability_review: false,
            archived: false,
            disabled_hook_ids: Vec::new(),
            disabled_command_hook_keys: Vec::new(),
            disabled_mcp_keys: Vec::new(),
            capability_fingerprint: String::new(),
            last_error: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }
}

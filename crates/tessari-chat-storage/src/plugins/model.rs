//! Public input and record models of the plugins domain (DB-free).

use super::PluginEntity;

/// How a plugin was installed or linked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PluginOrigin {
    /// Copied into the home `plugins` directory (or dropped there).
    #[default]
    ManagedFolder,
    /// Cloned from a git repository.
    Git,
    /// Linked in place at an external folder path (no copy).
    External,
    /// Installed from a marketplace entry.
    Marketplace,
}

impl PluginOrigin {
    /// Stable persisted string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ManagedFolder => "managed_folder",
            Self::Git => "git",
            Self::External => "external",
            Self::Marketplace => "marketplace",
        }
    }

    /// Parses the persisted string back into the enum.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "managed_folder" => Some(Self::ManagedFolder),
            "git" => Some(Self::Git),
            "external" => Some(Self::External),
            "marketplace" => Some(Self::Marketplace),
            _ => None,
        }
    }
}

/// Input used to register or upsert a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPlugin {
    /// Manifest or folder name (namespace prefix).
    pub name: String,
    /// Human display name (defaults to `name` when empty).
    pub display_name: String,
    /// One-line description.
    pub description: String,
    /// Version string.
    pub version: String,
    /// Origin kind.
    pub origin: PluginOrigin,
    /// Plugin folder path (unique key).
    pub plugin_dir: String,
    /// Git repository root if cloned from git.
    pub git_root: Option<String>,
    /// Repository URL if cloned from git.
    pub repo_url: Option<String>,
    /// Initial enabled state used ONLY on first insert.
    pub enabled: bool,
    /// Initial capability fingerprint.
    pub capability_fingerprint: String,
    /// Warnings / last error text from scan or install.
    pub last_error: Option<String>,
}

impl Default for NewPlugin {
    fn default() -> Self {
        Self {
            name: String::new(),
            display_name: String::new(),
            description: String::new(),
            version: String::new(),
            origin: PluginOrigin::default(),
            plugin_dir: String::new(),
            git_root: None,
            repo_url: None,
            enabled: true,
            capability_fingerprint: String::new(),
            last_error: None,
        }
    }
}

impl NewPlugin {
    /// Creates an input with sensible defaults (`enabled = true`).
    pub fn new(
        name: impl Into<String>,
        plugin_dir: impl Into<String>,
        origin: PluginOrigin,
    ) -> Self {
        let name = name.into();
        Self {
            display_name: name.clone(),
            name,
            plugin_dir: plugin_dir.into(),
            origin,
            ..Self::default()
        }
    }
}

/// Plugin record handed to consumers outside storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRecord {
    /// Registry key (plugin folder path).
    pub id: String,
    /// Plugin name (namespace prefix).
    pub name: String,
    /// Human display name.
    pub display_name: String,
    /// Description text.
    pub description: String,
    /// Version string.
    pub version: String,
    /// Origin kind.
    pub origin: PluginOrigin,
    /// Plugin folder path.
    pub plugin_dir: String,
    /// Git repository root if git-managed.
    pub git_root: Option<String>,
    /// Repository URL if git-managed.
    pub repo_url: Option<String>,
    /// Master enable flag.
    pub enabled: bool,
    /// External command hook trust flag.
    pub trust_command_hooks: bool,
    /// Pending capability review flag.
    pub pending_capability_review: bool,
    /// Archived (removed) flag.
    pub archived: bool,
    /// Disabled declarative rule ids.
    pub disabled_hook_ids: Vec<String>,
    /// Disabled command-hook entry keys.
    pub disabled_command_hook_keys: Vec<String>,
    /// Disabled MCP server keys.
    pub disabled_mcp_keys: Vec<String>,
    /// Capability fingerprint.
    pub capability_fingerprint: String,
    /// Last error/warning text.
    pub last_error: Option<String>,
}

impl From<PluginEntity> for PluginRecord {
    fn from(e: PluginEntity) -> Self {
        Self {
            id: e.id,
            name: e.name,
            display_name: e.display_name,
            description: e.description,
            version: e.version,
            origin: PluginOrigin::parse(&e.origin).unwrap_or_default(),
            plugin_dir: e.plugin_dir,
            git_root: e.git_root,
            repo_url: e.repo_url,
            enabled: e.enabled,
            trust_command_hooks: e.trust_command_hooks,
            pending_capability_review: e.pending_capability_review,
            archived: e.archived,
            disabled_hook_ids: e.disabled_hook_ids,
            disabled_command_hook_keys: e.disabled_command_hook_keys,
            disabled_mcp_keys: e.disabled_mcp_keys,
            capability_fingerprint: e.capability_fingerprint,
            last_error: e.last_error,
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

pub(crate) fn apply_meta(e: &mut PluginEntity, new: &NewPlugin) {
    e.name = new.name.clone();
    e.display_name = if new.display_name.trim().is_empty() {
        new.name.clone()
    } else {
        new.display_name.clone()
    };
    e.description = new.description.clone();
    e.version = new.version.clone();
    e.origin = new.origin.as_str().to_string();
    e.plugin_dir = new.plugin_dir.clone();
    e.git_root = new.git_root.clone();
    e.repo_url = new.repo_url.clone();
    e.last_error = new.last_error.clone();
    e.updated_at_ms = now_ms();
}

pub(crate) fn entity_from_new(new: &NewPlugin) -> PluginEntity {
    let mut e = PluginEntity {
        id: new.plugin_dir.clone(),
        enabled: new.enabled,
        created_at_ms: now_ms(),
        updated_at_ms: now_ms(),
        capability_fingerprint: new.capability_fingerprint.clone(),
        ..PluginEntity::default()
    };
    apply_meta(&mut e, new);
    e
}

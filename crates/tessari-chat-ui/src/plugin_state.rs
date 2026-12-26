//! UI-facing plugin view-model items (mapped from storage service records in app crate).

/// One installed or registered plugin as shown on the Settings Plugins screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginItem {
    /// Registry key (plugin folder path).
    pub id: String,
    /// Plugin namespace name.
    pub name: String,
    /// Human display name.
    pub display_name: String,
    /// Short description.
    pub description: String,
    /// Version label (may be empty).
    pub version: String,
    /// Origin label text.
    pub origin: String,
    /// Plugin directory path on disk.
    pub plugin_dir: String,
    /// Master enable state.
    pub enabled: bool,
    /// Whether plugin is a git checkout with pull updates.
    pub is_git: bool,
    /// Whether external command hooks are trusted.
    pub trust_command_hooks: bool,
    /// Whether updated capabilities await user review.
    pub pending_capability_review: bool,
}

//! tessari-chat constants: every magic value with its unit and reason.

/// Application display name.
pub const APP_NAME: &str = "Tessari Chat";

/// macOS bundle identifier (App Store Connect: ai.tessari.macos.chat).
pub const BUNDLE_ID: &str = "ai.tessari.macos.chat";

/// Semantic version of the application (single source: workspace manifest).
pub const APP_VERSION: &str = "0.0.1";

/// Default root of all application data (database, models).
/// The models directory is user-configurable in settings; this is the default only.
pub const DEFAULT_DATA_ROOT: &str = ".tessari.ai/tessari-chat";

/// Directory (under the data root) holding the TessariKV database.
pub const DB_DIR: &str = "db";

/// Default directory (under the data root) holding downloaded models.
pub const DEFAULT_MODELS_DIR: &str = "models";

/// Environment variable overriding the data root (development override).
pub const DATA_ROOT_ENV: &str = "TESSARI_CHAT_DATA_ROOT";

/// Directory (under the data root) holding user-installed skills.
pub const SKILLS_DIR: &str = "skills";

/// TessariKV keyspace names, resolved once at open.
pub const CHATS_KEYSPACE: &str = "chats";
pub const MESSAGES_KEYSPACE: &str = "messages";
pub const PROJECTS_KEYSPACE: &str = "projects";
pub const SETTINGS_KEYSPACE: &str = "settings";
pub const SKILLS_KEYSPACE: &str = "skills";

/// Page size for storage scans (entries per scan call).
pub const SCAN_PAGE_LIMIT: usize = 256;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_root_layout_is_stable() {
        assert_eq!(DEFAULT_DATA_ROOT, ".tessari.ai/tessari-chat");
        assert_eq!(DB_DIR, "db");
        assert_eq!(DEFAULT_MODELS_DIR, "models");
    }
}

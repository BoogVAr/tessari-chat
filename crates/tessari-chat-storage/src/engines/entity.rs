//! DB row representations (exact copies of what is stored).

use serde::{Deserialize, Serialize};

/// Stored engine registry row. The id is the engine key (`llama.cpp`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EngineEntity {
    /// Registry key: the engine id (`llama.cpp`).
    pub id: String,
    /// Engine family: `language`, `media`, `audio`, `voice`.
    pub kind: String,
    /// Installed build/version (release tag plus smoke-run version string).
    pub version: String,
    /// Absolute path of the installed engine directory.
    pub install_path: String,
    /// Download source the build came from.
    pub source_url: String,
    /// Install time (unix millis).
    pub installed_at_millis: i64,
    /// Last update time (unix millis).
    pub updated_at_millis: i64,
}

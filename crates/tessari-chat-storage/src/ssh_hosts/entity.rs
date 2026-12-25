//! SSH host DB row representation (no passwords or private key bytes).

use serde::{Deserialize, Serialize};
use tessari_chat_types::DEFAULT_SSH_PORT;

/// Stored SSH host row keyed by `id`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SshHostEntity {
    pub id: String,
    pub name: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub identity_file: Option<String>,
    pub added_from_config: bool,
    pub created_at_ms: u64,
}

impl Default for SshHostEntity {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            hostname: String::new(),
            port: DEFAULT_SSH_PORT,
            username: String::new(),
            identity_file: None,
            added_from_config: false,
            created_at_ms: 0,
        }
    }
}

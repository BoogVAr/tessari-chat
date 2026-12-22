//! Settings repository trait (crate-internal).

use async_trait::async_trait;

use crate::Result;

/// Raw string key-value persistence for settings values (JSON-encoded by the service).
#[async_trait]
pub(crate) trait SettingsRepository: Send + Sync {
    /// Reads a value; `Ok(None)` when the key is absent.
    async fn get(&self, key: &str) -> Result<Option<String>>;

    /// Inserts or replaces a value.
    async fn set(&self, key: &str, value: &str) -> Result<()>;
}

//! Plugin registry repository trait (crate-internal; services are public).

use async_trait::async_trait;

use super::PluginEntity;
use crate::Result;

/// Persistence operations for the plugin registry.
#[async_trait]
pub(crate) trait PluginsRepository: Send + Sync {
    /// Inserts or replaces a plugin row.
    async fn save(&self, plugin: &PluginEntity) -> Result<()>;

    /// Loads one plugin row by id.
    async fn get(&self, id: &str) -> Result<Option<PluginEntity>>;

    /// Lists every plugin row (including archived rows).
    async fn list(&self) -> Result<Vec<PluginEntity>>;
}

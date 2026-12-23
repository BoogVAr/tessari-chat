//! Model-settings repository trait (crate-internal; services are the public API).

use async_trait::async_trait;

use super::ModelSettingsEntity;
use crate::Result;

/// Persistence operations for per-model load settings.
#[async_trait]
pub(crate) trait ModelSettingsRepository: Send + Sync {
    /// Inserts or replaces the settings row of one model.
    async fn save(&self, settings: &ModelSettingsEntity) -> Result<()>;

    /// Loads the settings row of one model.
    async fn get(&self, model_path: &str) -> Result<Option<ModelSettingsEntity>>;

    /// Lists every settings row.
    async fn list(&self) -> Result<Vec<ModelSettingsEntity>>;

    /// Deletes the settings row of one model.
    async fn delete(&self, model_path: &str) -> Result<()>;
}

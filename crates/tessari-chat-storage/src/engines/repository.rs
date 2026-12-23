//! Engine registry repository trait (crate-internal; services are the public API).

use async_trait::async_trait;

use super::EngineEntity;
use crate::Result;

/// Persistence operations for the engine registry.
#[async_trait]
pub(crate) trait EngineRepository: Send + Sync {
    /// Inserts or replaces a registry row.
    async fn save(&self, engine: &EngineEntity) -> Result<()>;

    /// Loads one registry row.
    async fn get(&self, id: &str) -> Result<Option<EngineEntity>>;

    /// Lists every registry row.
    async fn list(&self) -> Result<Vec<EngineEntity>>;

    /// Deletes one registry row.
    async fn delete(&self, id: &str) -> Result<()>;
}

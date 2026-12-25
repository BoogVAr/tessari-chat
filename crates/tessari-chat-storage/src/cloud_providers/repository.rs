//! Cloud providers repository trait (crate-internal; services are the public API).

use async_trait::async_trait;

use super::entity::CloudProviderEntity;
use crate::Result;

/// Persistence operations for cloud provider rows (queries only, no business rules).
#[async_trait]
pub(crate) trait CloudProvidersRepository: Send + Sync {
    /// Inserts or replaces one cloud provider row by `entity.id`.
    async fn save(&self, entity: &CloudProviderEntity) -> Result<()>;

    /// Loads one cloud provider row by `id`.
    async fn get(&self, id: &str) -> Result<Option<CloudProviderEntity>>;

    /// Lists all cloud provider rows.
    async fn list(&self) -> Result<Vec<CloudProviderEntity>>;

    /// Deletes one cloud provider row by `id` (no-op if absent).
    async fn delete(&self, id: &str) -> Result<()>;
}

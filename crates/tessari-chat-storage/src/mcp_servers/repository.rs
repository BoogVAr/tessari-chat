//! MCP servers repository trait (crate-internal; services are the public API).

use async_trait::async_trait;

use super::entity::McpServerEntity;
use crate::Result;

/// Persistence operations for MCP server rows (queries only, no business rules).
#[async_trait]
pub(crate) trait McpServersRepository: Send + Sync {
    /// Inserts or replaces one MCP server row by `entity.id`.
    async fn save(&self, entity: &McpServerEntity) -> Result<()>;

    /// Atomically inserts or replaces all given rows in one engine batch.
    async fn save_batch(&self, entities: &[McpServerEntity]) -> Result<()>;

    /// Loads one MCP server row by `id`.
    async fn get(&self, id: &str) -> Result<Option<McpServerEntity>>;

    /// Lists all MCP server rows.
    async fn list(&self) -> Result<Vec<McpServerEntity>>;

    /// Deletes one MCP server row by `id` (no-op if absent).
    async fn delete(&self, id: &str) -> Result<()>;
}

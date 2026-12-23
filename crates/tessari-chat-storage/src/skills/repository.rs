//! Skill registry repository trait (crate-internal; services are the public API).

use async_trait::async_trait;

use super::SkillEntity;
use crate::Result;

/// Persistence operations for the skill registry.
#[async_trait]
pub(crate) trait SkillRepository: Send + Sync {
    /// Inserts or replaces a registry row.
    async fn save(&self, skill: &SkillEntity) -> Result<()>;

    /// Loads one registry row.
    async fn get(&self, id: &str) -> Result<Option<SkillEntity>>;

    /// Lists every registry row.
    async fn list(&self) -> Result<Vec<SkillEntity>>;

    /// Deletes one registry row.
    async fn delete(&self, id: &str) -> Result<()>;
}

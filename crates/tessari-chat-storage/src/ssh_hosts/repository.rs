//! SSH hosts repository trait (crate-internal queries only).

use async_trait::async_trait;

use super::entity::SshHostEntity;
use crate::Result;

#[async_trait]
pub(crate) trait SshHostsRepository: Send + Sync {
    async fn save(&self, entity: &SshHostEntity) -> Result<()>;
    async fn get(&self, id: &str) -> Result<Option<SshHostEntity>>;
    async fn list(&self) -> Result<Vec<SshHostEntity>>;
    async fn delete(&self, id: &str) -> Result<()>;
}

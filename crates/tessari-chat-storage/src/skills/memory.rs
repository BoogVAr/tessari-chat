//! In-memory repository backend (process-lifetime data; tests).

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

use super::{SkillEntity, SkillRepository};
use crate::Result;

#[derive(Default)]
pub(crate) struct MemorySkillRepository {
    // bgv-allow(shared-map-lock): cfg(test) fake mirroring MemoryChatRepository; single-threaded tests.
    state: Mutex<HashMap<String, SkillEntity>>,
}

#[async_trait]
impl SkillRepository for MemorySkillRepository {
    async fn save(&self, skill: &SkillEntity) -> Result<()> {
        self.state
            .lock()
            .expect("memory repository poisoned")
            .insert(skill.id.clone(), skill.clone());
        Ok(())
    }

    async fn get(&self, id: &str) -> Result<Option<SkillEntity>> {
        Ok(self
            .state
            .lock()
            .expect("memory repository poisoned")
            .get(id)
            .cloned())
    }

    async fn list(&self) -> Result<Vec<SkillEntity>> {
        Ok(self
            .state
            .lock()
            .expect("memory repository poisoned")
            .values()
            .cloned()
            .collect())
    }

    async fn delete(&self, id: &str) -> Result<()> {
        self.state
            .lock()
            .expect("memory repository poisoned")
            .remove(id);
        Ok(())
    }
}

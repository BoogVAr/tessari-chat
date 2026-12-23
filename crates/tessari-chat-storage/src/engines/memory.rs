//! In-memory repository backend (process-lifetime data; tests).

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

use super::{EngineEntity, EngineRepository};
use crate::Result;

#[derive(Default)]
pub(crate) struct MemoryEngineRepository {
    // bgv-allow(shared-map-lock): cfg(test) fake mirroring MemorySkillRepository; single-threaded tests.
    state: Mutex<HashMap<String, EngineEntity>>,
}

#[async_trait]
impl EngineRepository for MemoryEngineRepository {
    async fn save(&self, engine: &EngineEntity) -> Result<()> {
        self.state
            .lock()
            .expect("memory repository poisoned")
            .insert(engine.id.clone(), engine.clone());
        Ok(())
    }

    async fn get(&self, id: &str) -> Result<Option<EngineEntity>> {
        Ok(self
            .state
            .lock()
            .expect("memory repository poisoned")
            .get(id)
            .cloned())
    }

    async fn list(&self) -> Result<Vec<EngineEntity>> {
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

//! In-memory repository backend (process-lifetime data; tests).

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

use super::{ModelSettingsEntity, ModelSettingsRepository};
use crate::Result;

#[derive(Default)]
pub(crate) struct MemoryModelSettingsRepository {
    // bgv-allow(shared-map-lock): cfg(test) fake mirroring MemoryEngineRepository; single-threaded tests.
    state: Mutex<HashMap<String, ModelSettingsEntity>>,
}

#[async_trait]
impl ModelSettingsRepository for MemoryModelSettingsRepository {
    async fn save(&self, settings: &ModelSettingsEntity) -> Result<()> {
        self.state
            .lock()
            .expect("memory repository poisoned")
            .insert(settings.model_path.clone(), settings.clone());
        Ok(())
    }

    async fn get(&self, model_path: &str) -> Result<Option<ModelSettingsEntity>> {
        Ok(self
            .state
            .lock()
            .expect("memory repository poisoned")
            .get(model_path)
            .cloned())
    }

    async fn list(&self) -> Result<Vec<ModelSettingsEntity>> {
        Ok(self
            .state
            .lock()
            .expect("memory repository poisoned")
            .values()
            .cloned()
            .collect())
    }

    async fn delete(&self, model_path: &str) -> Result<()> {
        self.state
            .lock()
            .expect("memory repository poisoned")
            .remove(model_path);
        Ok(())
    }
}

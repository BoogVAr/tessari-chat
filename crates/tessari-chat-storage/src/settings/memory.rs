//! In-memory settings backend.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

use super::SettingsRepository;
use crate::Result;

#[derive(Default)]
pub(crate) struct MemorySettingsRepository {
    values: Mutex<HashMap<String, String>>,
}

#[async_trait]
impl SettingsRepository for MemorySettingsRepository {
    async fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .values
            .lock()
            .expect("memory settings repository poisoned")
            .get(key)
            .cloned())
    }

    async fn set(&self, key: &str, value: &str) -> Result<()> {
        self.values
            .lock()
            .expect("memory settings repository poisoned")
            .insert(key.to_string(), value.to_string());
        Ok(())
    }
}

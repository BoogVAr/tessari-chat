//! Settings service: typed JSON values over the raw key-value repository.

use std::sync::Arc;

use super::SettingsRepository;
use crate::Result;

/// Application settings: every value is a JSON-encoded setting stored in the database.
#[derive(Clone)]
pub struct SettingsService {
    repository: Arc<dyn SettingsRepository>,
}

impl SettingsService {
    /// Crate-internal constructor (aggregate assembles repositories).
    pub(crate) fn new(repository: Arc<dyn SettingsRepository>) -> Self {
        Self { repository }
    }

    /// Reads and decodes a setting; `Ok(None)` when unset or unsettable.
    pub async fn get<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        match self.repository.get(key).await? {
            Some(raw) => {
                Ok(Some(serde_json::from_str(&raw).map_err(|error| {
                    crate::Error::Decode(error.to_string())
                })?))
            }
            None => Ok(None),
        }
    }

    /// Encodes and stores a setting.
    pub async fn set<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let raw = serde_json::to_string(value)
            .map_err(|error| crate::Error::Decode(error.to_string()))?;
        self.repository.set(key, &raw).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> SettingsService {
        SettingsService::new(std::sync::Arc::new(
            crate::settings::MemorySettingsRepository::default(),
        ))
    }

    #[tokio::test]
    async fn round_trips_typed_values() {
        let service = service();
        assert!(service.get::<u64>("models.max").await.unwrap().is_none());
        service.set("models.max", &42_u64).await.unwrap();
        assert_eq!(service.get::<u64>("models.max").await.unwrap(), Some(42));
    }
}

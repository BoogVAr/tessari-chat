//! TessariKV repository backend (durable, survives restarts).

use tessari_chat_constants::{MODEL_SETTINGS_KEYSPACE, SCAN_PAGE_LIMIT};
use tessarikv::{Db, ReadOptions, ScanPage, WriteBatch, WriteOptions};

use super::{ModelSettingsEntity, ModelSettingsRepository};
use crate::Result;

const SETTINGS_KEY_PREFIX: &[u8] = b"model-settings/";

/// Repository over a TessariKV database.
pub(crate) struct TessariKvModelSettingsRepository {
    db: std::sync::Arc<Db>,
    settings: tessarikv::KeyspaceId,
}

impl TessariKvModelSettingsRepository {
    /// Resolves the keyspace once at open (they are named at every open).
    pub(crate) async fn new(db: std::sync::Arc<Db>) -> Result<Self> {
        let settings = db.keyspace(MODEL_SETTINGS_KEYSPACE).ok_or_else(|| {
            crate::Error::Engine(format!(
                "{MODEL_SETTINGS_KEYSPACE} keyspace missing at open"
            ))
        })?;
        Ok(Self { db, settings })
    }

    fn key(model_path: &str) -> Vec<u8> {
        let mut key = SETTINGS_KEY_PREFIX.to_vec();
        key.extend_from_slice(model_path.as_bytes());
        key
    }

    async fn put(&self, key: Vec<u8>, value: Vec<u8>) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .put(self.settings, &key, &value)
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        // Default WriteOptions carry Durability::Sync: an acknowledged write survives a crash.
        self.db.write(&batch, &WriteOptions::default()).await?;
        Ok(())
    }
}

fn encode<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|error| crate::Error::Decode(error.to_string()))
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|error| crate::Error::Decode(error.to_string()))
}

#[async_trait::async_trait]
impl ModelSettingsRepository for TessariKvModelSettingsRepository {
    async fn save(&self, settings: &ModelSettingsEntity) -> Result<()> {
        self.put(Self::key(&settings.model_path), encode(settings)?)
            .await
    }

    async fn get(&self, model_path: &str) -> Result<Option<ModelSettingsEntity>> {
        match self
            .db
            .get(
                self.settings,
                &Self::key(model_path),
                &ReadOptions::default(),
            )
            .await?
        {
            Some(bytes) => Ok(Some(decode(&bytes)?)),
            None => Ok(None),
        }
    }

    async fn list(&self) -> Result<Vec<ModelSettingsEntity>> {
        let mut entries = Vec::new();
        let mut start = SETTINGS_KEY_PREFIX.to_vec();
        loop {
            let ScanPage {
                entries: page,
                next,
            } = self
                .db
                .scan(
                    self.settings,
                    &start,
                    None,
                    SCAN_PAGE_LIMIT,
                    &ReadOptions::default(),
                )
                .await?;
            let last = page.last().map(|(key, _)| key.clone());
            entries.extend(page);
            match next {
                Some(next) => start = next,
                None => break,
            }
            if last.as_deref() == Some(start.as_slice()) {
                break;
            }
        }
        entries
            .iter()
            .filter(|(key, _)| key.starts_with(SETTINGS_KEY_PREFIX))
            .map(|(_, value)| decode::<ModelSettingsEntity>(value))
            .collect()
    }

    async fn delete(&self, model_path: &str) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .delete(self.settings, &Self::key(model_path))
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        self.db.write(&batch, &WriteOptions::default()).await?;
        Ok(())
    }
}

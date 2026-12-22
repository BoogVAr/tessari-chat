//! TessariKV settings backend.

use tessari_chat_constants::SETTINGS_KEYSPACE;
use tessarikv::{Db, ReadOptions, WriteBatch, WriteOptions};

use super::SettingsRepository;
use crate::Result;

/// Settings repository over the `settings` keyspace.
pub(crate) struct TessariKvSettingsRepository {
    db: std::sync::Arc<Db>,
    keyspace: tessarikv::KeyspaceId,
}

impl TessariKvSettingsRepository {
    /// Resolves the keyspace once at open.
    pub(crate) async fn new(db: std::sync::Arc<Db>) -> Result<Self> {
        let keyspace = db.keyspace(SETTINGS_KEYSPACE).ok_or_else(|| {
            crate::Error::Engine(format!("{SETTINGS_KEYSPACE} keyspace missing at open"))
        })?;
        Ok(Self { db, keyspace })
    }
}

#[async_trait::async_trait]
impl SettingsRepository for TessariKvSettingsRepository {
    async fn get(&self, key: &str) -> Result<Option<String>> {
        match self
            .db
            .get(self.keyspace, key.as_bytes(), &ReadOptions::default())
            .await?
        {
            Some(bytes) => {
                Ok(Some(String::from_utf8(bytes).map_err(|error| {
                    crate::Error::Decode(error.to_string())
                })?))
            }
            None => Ok(None),
        }
    }

    async fn set(&self, key: &str, value: &str) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .put(self.keyspace, key.as_bytes(), value.as_bytes())
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        self.db.write(&batch, &WriteOptions::default()).await?;
        Ok(())
    }
}

//! TessariKV repository backend (durable, survives restarts).

use tessari_chat_constants::{ENGINES_KEYSPACE, SCAN_PAGE_LIMIT};
use tessarikv::{Db, ReadOptions, ScanPage, WriteBatch, WriteOptions};

use super::{EngineEntity, EngineRepository};
use crate::Result;

const ENGINE_KEY_PREFIX: &[u8] = b"engine/";

/// Repository over a TessariKV database.
pub(crate) struct TessariKvEngineRepository {
    db: std::sync::Arc<Db>,
    engines: tessarikv::KeyspaceId,
}

impl TessariKvEngineRepository {
    /// Resolves the keyspace once at open (they are named at every open).
    pub(crate) async fn new(db: std::sync::Arc<Db>) -> Result<Self> {
        let engines = db.keyspace(ENGINES_KEYSPACE).ok_or_else(|| {
            crate::Error::Engine(format!("{ENGINES_KEYSPACE} keyspace missing at open"))
        })?;
        Ok(Self { db, engines })
    }

    fn key(id: &str) -> Vec<u8> {
        let mut key = ENGINE_KEY_PREFIX.to_vec();
        key.extend_from_slice(id.as_bytes());
        key
    }

    async fn put(&self, key: Vec<u8>, value: Vec<u8>) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .put(self.engines, &key, &value)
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
impl EngineRepository for TessariKvEngineRepository {
    async fn save(&self, engine: &EngineEntity) -> Result<()> {
        self.put(Self::key(&engine.id), encode(engine)?).await
    }

    async fn get(&self, id: &str) -> Result<Option<EngineEntity>> {
        match self
            .db
            .get(self.engines, &Self::key(id), &ReadOptions::default())
            .await?
        {
            Some(bytes) => Ok(Some(decode(&bytes)?)),
            None => Ok(None),
        }
    }

    async fn list(&self) -> Result<Vec<EngineEntity>> {
        let mut entries = Vec::new();
        let mut start = ENGINE_KEY_PREFIX.to_vec();
        loop {
            let ScanPage {
                entries: page,
                next,
            } = self
                .db
                .scan(
                    self.engines,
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
            .filter(|(key, _)| key.starts_with(ENGINE_KEY_PREFIX))
            .map(|(_, value)| decode::<EngineEntity>(value))
            .collect()
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .delete(self.engines, &Self::key(id))
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        self.db.write(&batch, &WriteOptions::default()).await?;
        Ok(())
    }
}

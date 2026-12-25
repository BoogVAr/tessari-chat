//! TessariKV MCP servers repository backend (durable, survives restarts).

use tessari_chat_constants::{MCP_SERVERS_KEYSPACE, SCAN_PAGE_LIMIT};
use tessarikv::{Db, ReadOptions, ScanPage, WriteBatch, WriteOptions};

use super::entity::McpServerEntity;
use super::repository::McpServersRepository;
use crate::Result;

const MCP_SERVER_KEY_PREFIX: &[u8] = b"mcp-server/";

/// Repository over a TessariKV database.
pub(crate) struct TessariKvMcpServersRepository {
    db: std::sync::Arc<Db>,
    keyspace: tessarikv::KeyspaceId,
}

impl TessariKvMcpServersRepository {
    /// Resolves the named keyspace once at open.
    pub(crate) async fn new(db: std::sync::Arc<Db>) -> Result<Self> {
        let keyspace = db.keyspace(MCP_SERVERS_KEYSPACE).ok_or_else(|| {
            crate::Error::Engine(format!("{MCP_SERVERS_KEYSPACE} keyspace missing at open"))
        })?;
        Ok(Self { db, keyspace })
    }

    fn key(id: &str) -> Vec<u8> {
        let mut key = MCP_SERVER_KEY_PREFIX.to_vec();
        key.extend_from_slice(id.as_bytes());
        key
    }

    async fn put(&self, key: Vec<u8>, value: Vec<u8>) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .put(self.keyspace, &key, &value)
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        // Default WriteOptions carry Durability::Sync: acknowledged writes survive a crash.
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
impl McpServersRepository for TessariKvMcpServersRepository {
    async fn save(&self, entity: &McpServerEntity) -> Result<()> {
        self.put(Self::key(&entity.id), encode(entity)?).await
    }

    async fn save_batch(&self, entities: &[McpServerEntity]) -> Result<()> {
        if entities.is_empty() {
            return Ok(());
        }
        let mut batch = WriteBatch::new();
        for entity in entities {
            let key = Self::key(&entity.id);
            let value = encode(entity)?;
            batch
                .put(self.keyspace, &key, &value)
                .map_err(|error| crate::Error::Engine(error.to_string()))?;
        }
        self.db.write(&batch, &WriteOptions::default()).await?;
        Ok(())
    }

    async fn get(&self, id: &str) -> Result<Option<McpServerEntity>> {
        match self
            .db
            .get(self.keyspace, &Self::key(id), &ReadOptions::default())
            .await?
        {
            Some(bytes) => Ok(Some(decode(&bytes)?)),
            None => Ok(None),
        }
    }

    async fn list(&self) -> Result<Vec<McpServerEntity>> {
        let mut entries = Vec::new();
        let mut start = MCP_SERVER_KEY_PREFIX.to_vec();
        loop {
            let ScanPage {
                entries: page,
                next,
            } = self
                .db
                .scan(
                    self.keyspace,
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
            .filter(|(key, _)| key.starts_with(MCP_SERVER_KEY_PREFIX))
            .map(|(_, value)| decode::<McpServerEntity>(value))
            .collect()
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .delete(self.keyspace, &Self::key(id))
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        self.db.write(&batch, &WriteOptions::default()).await?;
        Ok(())
    }
}

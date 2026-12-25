//! TessariKV SSH hosts repository backend (durable across restarts).

use tessari_chat_constants::{SCAN_PAGE_LIMIT, SSH_HOSTS_KEYSPACE};
use tessarikv::{Db, ReadOptions, ScanPage, WriteBatch, WriteOptions};

use super::entity::SshHostEntity;
use super::repository::SshHostsRepository;
use crate::Result;

const SSH_HOST_KEY_PREFIX: &[u8] = b"ssh-host/";

pub(crate) struct TessariKvSshHostsRepository {
    db: std::sync::Arc<Db>,
    keyspace: tessarikv::KeyspaceId,
}

impl TessariKvSshHostsRepository {
    pub(crate) async fn new(db: std::sync::Arc<Db>) -> Result<Self> {
        let keyspace = db.keyspace(SSH_HOSTS_KEYSPACE).ok_or_else(|| {
            crate::Error::Engine(format!("{SSH_HOSTS_KEYSPACE} keyspace missing at open"))
        })?;
        Ok(Self { db, keyspace })
    }

    fn key(id: &str) -> Vec<u8> {
        let mut key = SSH_HOST_KEY_PREFIX.to_vec();
        key.extend_from_slice(id.as_bytes());
        key
    }

    async fn put(&self, key: Vec<u8>, value: Vec<u8>) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .put(self.keyspace, &key, &value)
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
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
impl SshHostsRepository for TessariKvSshHostsRepository {
    async fn save(&self, entity: &SshHostEntity) -> Result<()> {
        self.put(Self::key(&entity.id), encode(entity)?).await
    }

    async fn get(&self, id: &str) -> Result<Option<SshHostEntity>> {
        match self
            .db
            .get(self.keyspace, &Self::key(id), &ReadOptions::default())
            .await?
        {
            Some(bytes) => Ok(Some(decode(&bytes)?)),
            None => Ok(None),
        }
    }

    async fn list(&self) -> Result<Vec<SshHostEntity>> {
        let mut entries = Vec::new();
        let mut start = SSH_HOST_KEY_PREFIX.to_vec();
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
            .filter(|(key, _)| key.starts_with(SSH_HOST_KEY_PREFIX))
            .map(|(_, value)| decode::<SshHostEntity>(value))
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

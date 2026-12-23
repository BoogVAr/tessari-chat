//! TessariKV repository backend (durable, survives restarts).

use tessari_chat_constants::{SCAN_PAGE_LIMIT, SKILLS_KEYSPACE};
use tessarikv::{Db, ReadOptions, ScanPage, WriteBatch, WriteOptions};

use super::{SkillEntity, SkillRepository};
use crate::Result;

const SKILL_KEY_PREFIX: &[u8] = b"skill/";

/// Repository over a TessariKV database.
pub(crate) struct TessariKvSkillRepository {
    db: std::sync::Arc<Db>,
    skills: tessarikv::KeyspaceId,
}

impl TessariKvSkillRepository {
    /// Resolves the keyspace once at open (they are named at every open).
    pub(crate) async fn new(db: std::sync::Arc<Db>) -> Result<Self> {
        let skills = db.keyspace(SKILLS_KEYSPACE).ok_or_else(|| {
            crate::Error::Engine(format!("{SKILLS_KEYSPACE} keyspace missing at open"))
        })?;
        Ok(Self { db, skills })
    }

    fn key(id: &str) -> Vec<u8> {
        let mut key = SKILL_KEY_PREFIX.to_vec();
        key.extend_from_slice(id.as_bytes());
        key
    }

    async fn put(&self, key: Vec<u8>, value: Vec<u8>) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .put(self.skills, &key, &value)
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
impl SkillRepository for TessariKvSkillRepository {
    async fn save(&self, skill: &SkillEntity) -> Result<()> {
        self.put(Self::key(&skill.id), encode(skill)?).await
    }

    async fn get(&self, id: &str) -> Result<Option<SkillEntity>> {
        match self
            .db
            .get(self.skills, &Self::key(id), &ReadOptions::default())
            .await?
        {
            Some(bytes) => Ok(Some(decode(&bytes)?)),
            None => Ok(None),
        }
    }

    async fn list(&self) -> Result<Vec<SkillEntity>> {
        let mut entries = Vec::new();
        let mut start = SKILL_KEY_PREFIX.to_vec();
        loop {
            let ScanPage {
                entries: page,
                next,
            } = self
                .db
                .scan(
                    self.skills,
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
            .filter(|(key, _)| key.starts_with(SKILL_KEY_PREFIX))
            .map(|(_, value)| decode::<SkillEntity>(value))
            .collect()
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let mut batch = WriteBatch::new();
        batch
            .delete(self.skills, &Self::key(id))
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        self.db.write(&batch, &WriteOptions::default()).await?;
        Ok(())
    }
}

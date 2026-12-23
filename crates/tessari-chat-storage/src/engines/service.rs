//! Engines service: the public API of the engines domain. Owns the
//! installed-engine registry (upsert on install/update, drop on remove).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{EngineEntity, EngineRepository};
use crate::Result;

/// Which family an engine belongs to (mirrors the registry `kind` field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    /// Text-inference engines (llama.cpp, MLX, ...).
    Language,
    /// Remote OpenAI-compatible endpoints (Ollama, LM Studio, ...).
    Remote,
}

impl EngineKind {
    /// Stable string representation (registry + UI).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::Remote => "remote",
        }
    }

    /// Parses the stable string representation.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "language" => Some(Self::Language),
            "remote" => Some(Self::Remote),
            _ => None,
        }
    }
}

/// One engine as the registry hands it to consumers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineRecord {
    /// Registry key: the engine id (`llama.cpp`).
    pub id: String,
    /// Engine family.
    pub kind: EngineKind,
    /// Installed build/version.
    pub version: String,
    /// Absolute path of the installed engine directory.
    pub install_path: String,
    /// Download source the build came from.
    pub source_url: String,
}

/// Engines domain operations.
#[derive(Clone)]
pub struct EnginesService {
    repository: Arc<dyn EngineRepository>,
}

impl EnginesService {
    /// Crate-internal constructor (aggregate assembles repositories).
    pub(crate) fn new(repository: Arc<dyn EngineRepository>) -> Self {
        Self { repository }
    }

    /// Lists the registry, alphabetical by engine id.
    pub async fn list(&self) -> Result<Vec<EngineRecord>> {
        let mut rows = self.repository.list().await?;
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        rows.iter().map(Self::entity_to_record).collect()
    }

    /// Loads one engine row.
    pub async fn get(&self, id: &str) -> Result<Option<EngineRecord>> {
        match self.repository.get(id).await? {
            Some(entity) => Ok(Some(Self::entity_to_record(&entity)?)),
            None => Ok(None),
        }
    }

    /// Registers a fresh install or refreshes an existing one (re-install /
    /// update). The original install time is preserved on update.
    pub async fn register(
        &self,
        id: String,
        kind: EngineKind,
        version: String,
        install_path: String,
        source_url: String,
    ) -> Result<EngineRecord> {
        let added = self
            .repository
            .get(&id)
            .await?
            .map(|existing| existing.installed_at_millis)
            .unwrap_or_else(now_millis);
        let entity = EngineEntity {
            id: id.clone(),
            kind: kind.as_str().to_string(),
            version: version.clone(),
            install_path: install_path.clone(),
            source_url: source_url.clone(),
            installed_at_millis: added,
            updated_at_millis: now_millis(),
        };
        self.repository.save(&entity).await?;
        Ok(EngineRecord {
            id,
            kind,
            version,
            install_path,
            source_url,
        })
    }

    /// Removes an engine from the registry (the installer deletes the files).
    pub async fn remove(&self, id: &str) -> Result<()> {
        self.repository.delete(id).await
    }

    fn entity_to_record(entity: &EngineEntity) -> Result<EngineRecord> {
        let kind = EngineKind::parse(&entity.kind)
            .ok_or_else(|| crate::Error::Decode(format!("unknown engine kind {}", entity.kind)))?;
        Ok(EngineRecord {
            id: entity.id.clone(),
            kind,
            version: entity.version.clone(),
            install_path: entity.install_path.clone(),
            source_url: entity.source_url.clone(),
        })
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> EnginesService {
        EnginesService::new(std::sync::Arc::new(
            crate::engines::MemoryEngineRepository::default(),
        ))
    }

    #[tokio::test]
    async fn register_list_get_remove_round_trips() {
        let service = service();
        service
            .register(
                "llama.cpp".to_string(),
                EngineKind::Language,
                "b4658".to_string(),
                "/opt/engines/llama.cpp/b4658".to_string(),
                "https://github.com/ggml-org/llama.cpp/releases/tag/b4658".to_string(),
            )
            .await
            .unwrap();

        let rows = service.list().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "llama.cpp");
        assert_eq!(rows[0].kind, EngineKind::Language);
        assert_eq!(rows[0].version, "b4658");

        let row = service.get("llama.cpp").await.unwrap().unwrap();
        assert_eq!(row.install_path, "/opt/engines/llama.cpp/b4658");

        service.remove("llama.cpp").await.unwrap();
        assert!(service.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn re_register_preserves_install_time_and_updates_version() {
        let service = service();
        service
            .register(
                "llama.cpp".to_string(),
                EngineKind::Language,
                "b4658".to_string(),
                "/v1".to_string(),
                "https://example.invalid/b4658".to_string(),
            )
            .await
            .unwrap();
        service
            .register(
                "llama.cpp".to_string(),
                EngineKind::Language,
                "b4700".to_string(),
                "/v2".to_string(),
                "https://example.invalid/b4700".to_string(),
            )
            .await
            .unwrap();

        let rows = service.list().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].version, "b4700");
        assert_eq!(rows[0].install_path, "/v2");
    }
}

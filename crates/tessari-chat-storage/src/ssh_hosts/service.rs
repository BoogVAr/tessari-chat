//! SSH hosts domain service (validation, dedupe, CRUD over repository).

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tessari_chat_types::{validate_ssh_host_draft, SshConfigCandidate, SshHost, SshHostDraft};

use super::entity::SshHostEntity;
use super::repository::SshHostsRepository;
use crate::{Error, Result};

/// SSH host registry operations (DB only; never touches SSH config or remote files).
#[derive(Clone)]
pub struct SshHostService {
    repository: Arc<dyn SshHostsRepository>,
}

impl SshHostService {
    pub(crate) fn new(repository: Arc<dyn SshHostsRepository>) -> Self {
        Self { repository }
    }

    /// Adds a validated unique host profile to the registry.
    pub async fn add_host(&self, draft: SshHostDraft) -> Result<SshHost> {
        validate_ssh_host_draft(&draft).map_err(|e| Error::Validation(e.to_string()))?;
        let rows = self.repository.list().await?;
        if rows
            .iter()
            .any(|r| r.name.eq_ignore_ascii_case(&draft.name))
        {
            return Err(Error::Conflict("ssh host name already exists".to_string()));
        }
        let host = SshHost {
            id: uuid::Uuid::new_v4().to_string(),
            name: draft.name,
            hostname: draft.hostname,
            port: draft.port,
            username: draft.username,
            identity_file: draft.identity_file,
            added_from_config: draft.added_from_config,
        };
        self.repository.save(&entity_from_host(&host)).await?;
        Ok(host)
    }

    /// Imports one parsed config candidate (dedupes by alias/name case-insensitively).
    pub async fn import_candidate(&self, candidate: &SshConfigCandidate) -> Result<SshHost> {
        self.add_host(candidate.to_draft()).await
    }

    /// Lists hosts sorted case-insensitively by name.
    pub async fn list(&self) -> Result<Vec<SshHost>> {
        let mut rows = self.repository.list().await?;
        rows.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(rows.iter().map(host_from_entity).collect())
    }

    /// Loads one host by row id.
    pub async fn get(&self, id: &str) -> Result<Option<SshHost>> {
        Ok(self
            .repository
            .get(id)
            .await?
            .as_ref()
            .map(host_from_entity))
    }

    /// Finds a host by case-insensitive alias/name.
    pub async fn find_by_name(&self, name: &str) -> Result<Option<SshHost>> {
        Ok(self
            .list()
            .await?
            .into_iter()
            .find(|h| h.name.eq_ignore_ascii_case(name)))
    }

    /// Deletes only the registry DB row (never remote files or SSH config).
    pub async fn delete_host(&self, id: &str) -> Result<()> {
        self.repository.delete(id).await
    }
}

fn host_from_entity(e: &SshHostEntity) -> SshHost {
    SshHost {
        id: e.id.clone(),
        name: e.name.clone(),
        hostname: e.hostname.clone(),
        port: e.port,
        username: e.username.clone(),
        identity_file: e.identity_file.clone(),
        added_from_config: e.added_from_config,
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::from_millis(0))
        .as_millis()
        .min(u128::from(u64::MAX))
        .try_into()
        .unwrap_or(u64::MAX)
}

fn entity_from_host(h: &SshHost) -> SshHostEntity {
    SshHostEntity {
        id: h.id.clone(),
        name: h.name.clone(),
        hostname: h.hostname.clone(),
        port: h.port,
        username: h.username.clone(),
        identity_file: h.identity_file.clone(),
        added_from_config: h.added_from_config,
        created_at_ms: now_millis(),
    }
}

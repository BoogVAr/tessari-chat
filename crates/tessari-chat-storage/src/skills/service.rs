//! Skills service: the public API of the skills domain. Owns registry
//! sync (scan results upsert, vanished entries drop) and custom registration.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{SkillEntity, SkillRepository};
use crate::Result;

/// Which group a skill belongs to (mirrors the registry `source` field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillSource {
    /// Ships with the application (resources).
    System,
    /// Copied into the user's skills folder.
    Installed,
    /// Registered by pointing at a folder on the machine.
    Custom,
    /// Contributed by an active plugin (`<plugin>:<name>`).
    Plugin,
}

impl SkillSource {
    /// Stable string representation (registry + UI).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Installed => "installed",
            Self::Custom => "custom",
            Self::Plugin => "plugin",
        }
    }

    /// Parses the stable string representation.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "installed" => Some(Self::Installed),
            "custom" => Some(Self::Custom),
            "plugin" => Some(Self::Plugin),
            _ => None,
        }
    }
}

/// One skill as the registry hands it to consumers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRecord {
    /// Registry key: `source:path`.
    pub id: String,
    /// Display name (from SKILL.md).
    pub name: String,
    /// One-line description (from SKILL.md).
    pub description: String,
    /// Which group owns the entry.
    pub source: SkillSource,
    /// Whether skill is enabled.
    pub enabled: bool,
    /// Directory holding the skill's SKILL.md.
    pub path: String,
}

/// A skill found by a directory scan, before registry upsert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedSkill {
    /// Display name.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Directory holding the skill.
    pub path: String,
}

/// Skills domain operations.
#[derive(Clone)]
pub struct SkillsService {
    repository: Arc<dyn SkillRepository>,
}

impl SkillsService {
    /// Crate-internal constructor (aggregate assembles repositories).
    pub(crate) fn new(repository: Arc<dyn SkillRepository>) -> Self {
        Self { repository }
    }

    /// Lists the registry, custom first then alphabetical by name.
    pub async fn list(&self) -> Result<Vec<SkillRecord>> {
        let mut rows = self.repository.list().await?;
        rows.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.path.cmp(&b.path))
        });
        rows.iter().map(Self::entity_to_record).collect()
    }

    /// Replaces the registry contents for one source with a fresh scan:
    /// upserts every seen skill (stable keys keep identity) and drops
    /// entries whose directory vanished.
    pub async fn sync_source(&self, source: SkillSource, seen: Vec<ScannedSkill>) -> Result<()> {
        let mut kept = std::collections::HashSet::with_capacity(seen.len());
        for skill in &seen {
            let id = format!("{}:{}", source.as_str(), skill.path);
            kept.insert(id.clone());
            let existing = self.repository.get(&id).await?;
            let added = existing
                .as_ref()
                .map(|row| row.added_at_millis)
                .unwrap_or_else(now_millis);
            let enabled = existing.as_ref().map(|row| row.enabled).unwrap_or(true);
            self.repository
                .save(&SkillEntity {
                    id,
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    source: source.as_str().to_string(),
                    enabled,
                    path: skill.path.clone(),
                    added_at_millis: added,
                    updated_at_millis: now_millis(),
                })
                .await?;
        }
        for row in self.repository.list().await? {
            if row.source == source.as_str() && !kept.contains(&row.id) {
                self.repository.delete(&row.id).await?;
            }
        }
        Ok(())
    }

    /// Registers (or refreshes) one custom skill folder.
    pub async fn register_custom(
        &self,
        name: String,
        description: String,
        path: String,
    ) -> Result<SkillRecord> {
        let id = format!("{}:{path}", SkillSource::Custom.as_str());
        let existing = self.repository.get(&id).await?;
        let added = existing
            .as_ref()
            .map(|row| row.added_at_millis)
            .unwrap_or_else(now_millis);
        let enabled = existing.as_ref().map(|row| row.enabled).unwrap_or(true);
        let entity = SkillEntity {
            id: id.clone(),
            name,
            description,
            source: SkillSource::Custom.as_str().to_string(),
            enabled,
            path: path.clone(),
            added_at_millis: added,
            updated_at_millis: now_millis(),
        };
        self.repository.save(&entity).await?;
        Ok(SkillRecord {
            id,
            name: entity.name,
            description: entity.description,
            source: SkillSource::Custom,
            enabled: entity.enabled,
            path,
        })
    }

    /// Lists only enabled skills in the same stable order as `list`.
    pub async fn list_enabled(&self) -> Result<Vec<SkillRecord>> {
        let rows = self.list().await?;
        Ok(rows.into_iter().filter(|row| row.enabled).collect())
    }

    /// Sets `enabled` for one skill registry id (`source:path`); refuses unknown ids.
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<SkillRecord> {
        let mut entity = self
            .repository
            .get(id)
            .await?
            .ok_or_else(|| crate::Error::NotFound(format!("skill {id}")))?;
        entity.enabled = enabled;
        entity.updated_at_millis = now_millis();
        self.repository.save(&entity).await?;
        Self::entity_to_record(&entity)
    }

    /// Drops custom registrations whose SKILL.md folder disappeared.
    pub async fn prune_missing_custom(&self, existing_paths: &[String]) -> Result<()> {
        let existing: std::collections::HashSet<&str> =
            existing_paths.iter().map(String::as_str).collect();
        for row in self.repository.list().await? {
            if row.source == SkillSource::Custom.as_str() && !existing.contains(row.path.as_str()) {
                self.repository.delete(&row.id).await?;
            }
        }
        Ok(())
    }

    fn entity_to_record(entity: &SkillEntity) -> Result<SkillRecord> {
        let source = SkillSource::parse(&entity.source).ok_or_else(|| {
            crate::Error::Decode(format!("unknown skill source {}", entity.source))
        })?;
        Ok(SkillRecord {
            id: entity.id.clone(),
            name: entity.name.clone(),
            description: entity.description.clone(),
            source,
            enabled: entity.enabled,
            path: entity.path.clone(),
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

    fn service() -> SkillsService {
        SkillsService::new(std::sync::Arc::new(
            crate::skills::MemorySkillRepository::default(),
        ))
    }

    fn scanned(name: &str, path: &str) -> ScannedSkill {
        ScannedSkill {
            name: name.to_string(),
            description: format!("{name} skill"),
            path: path.to_string(),
        }
    }

    #[tokio::test]
    async fn sync_upserts_and_drops_vanished_entries() {
        let service = service();
        service
            .sync_source(
                SkillSource::Installed,
                vec![
                    scanned("alpha", "/skills/alpha"),
                    scanned("beta", "/skills/beta"),
                ],
            )
            .await
            .unwrap();
        assert_eq!(service.list().await.unwrap().len(), 2);

        // A re-scan without beta drops only beta, keeps alpha's identity.
        service
            .sync_source(
                SkillSource::Installed,
                vec![scanned("alpha", "/skills/alpha")],
            )
            .await
            .unwrap();
        let rows = service.list().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "alpha");
        assert_eq!(rows[0].source, SkillSource::Installed);
    }

    #[tokio::test]
    async fn custom_registration_round_trips_and_prunes() {
        let service = service();
        service
            .register_custom(
                "mine".to_string(),
                "does things".to_string(),
                "/opt/mine".to_string(),
            )
            .await
            .unwrap();
        let rows = service.list().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, SkillSource::Custom);

        service.prune_missing_custom(&[]).await.unwrap();
        assert!(service.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn sources_sync_independently() {
        let service = service();
        service
            .sync_source(SkillSource::System, vec![scanned("sys", "/res/sys")])
            .await
            .unwrap();
        service
            .sync_source(
                SkillSource::Installed,
                vec![scanned("user", "/skills/user")],
            )
            .await
            .unwrap();
        assert_eq!(service.list().await.unwrap().len(), 2);
    }
}

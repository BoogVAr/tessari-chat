//! Model-settings service: per-model launch preferences (W-X2/W-X1 knobs,
//! placement preset, context size, speculative drafter).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{ModelSettingsEntity, ModelSettingsRepository};
use crate::Result;

/// One model's saved launch preferences as the service hands them out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSettingsRecord {
    /// Absolute model file/directory path (the row key).
    pub model_path: String,
    /// Placement preset encoding: `balanced` | `full` | `room`.
    pub preset: String,
    /// Context window in thousands of tokens.
    pub context_k: u32,
    /// GPU layer offload encoding: `all` | `none` | `count:<n>`.
    pub gpu_layers: String,
    /// CPU threads; 0 = auto.
    pub threads: u32,
    /// Pin the model in RAM.
    pub mlock: bool,
    /// Speculative-decoding draft model path, when set.
    pub draft_model_path: Option<String>,
    /// Draft tokens per verification step.
    pub draft_max_tokens: u8,
    /// KV-cache key quantization (`f16` | `q8_0` | `q4_0`); W-X4.
    pub cache_k: String,
    /// KV-cache value quantization (`f16` | `q8_0` | `q4_0`); W-X4.
    pub cache_v: String,
    /// Flash attention flag; W-X4.
    pub flash_attn: bool,
    /// Untouched model pages may stay on the SSD (memory-map); false keeps
    /// the whole model resident in RAM; W-X4 tiering.
    pub ssd_spill: bool,
    /// GPU cache (MiB) for MoE experts kept in CPU RAM; 0 = disabled; W-X4.
    pub moe_cache_mib: u32,
    /// Keep MoE expert tensors in the CPU buffer; W-X4 tiering.
    pub experts_in_ram: bool,
    /// Strata drafter encoding: `mtp` | `dflash2`.
    pub drafting: String,
}

/// Model-settings domain operations.
#[derive(Clone)]
pub struct ModelSettingsService {
    repository: Arc<dyn ModelSettingsRepository>,
}

impl ModelSettingsService {
    /// Crate-internal constructor (aggregate assembles repositories).
    pub(crate) fn new(repository: Arc<dyn ModelSettingsRepository>) -> Self {
        Self { repository }
    }

    /// Loads the saved settings of one model.
    pub async fn get(&self, model_path: &str) -> Result<Option<ModelSettingsRecord>> {
        match self.repository.get(model_path).await? {
            Some(entity) => Ok(Some(Self::entity_to_record(entity))),
            None => Ok(None),
        }
    }

    /// Saves the launch preferences of one model (upsert).
    pub async fn save(&self, record: &ModelSettingsRecord) -> Result<()> {
        let entity = ModelSettingsEntity {
            model_path: record.model_path.clone(),
            preset: record.preset.clone(),
            context_k: record.context_k,
            gpu_layers: record.gpu_layers.clone(),
            threads: record.threads,
            mlock: record.mlock,
            draft_model_path: record.draft_model_path.clone(),
            draft_max_tokens: record.draft_max_tokens,
            cache_k: record.cache_k.clone(),
            cache_v: record.cache_v.clone(),
            flash_attn: record.flash_attn,
            ssd_spill: record.ssd_spill,
            moe_cache_mib: record.moe_cache_mib,
            experts_in_ram: record.experts_in_ram,
            drafting: record.drafting.clone(),
            updated_at_millis: now_millis(),
        };
        self.repository.save(&entity).await
    }

    /// Drops the settings of one model (called on model deletion).
    pub async fn remove(&self, model_path: &str) -> Result<()> {
        self.repository.delete(model_path).await
    }

    /// Drops settings whose model file no longer exists on disk. Runs during
    /// model discovery so stale rows do not accumulate.
    pub async fn prune_missing(&self) -> Result<u64> {
        let rows = self.repository.list().await?;
        let mut pruned = 0_u64;
        for row in rows {
            if !std::path::Path::new(&row.model_path).exists() {
                self.repository.delete(&row.model_path).await?;
                pruned = pruned.saturating_add(1);
            }
        }
        Ok(pruned)
    }

    fn entity_to_record(entity: ModelSettingsEntity) -> ModelSettingsRecord {
        ModelSettingsRecord {
            model_path: entity.model_path,
            preset: entity.preset,
            context_k: entity.context_k,
            gpu_layers: entity.gpu_layers,
            threads: entity.threads,
            mlock: entity.mlock,
            draft_model_path: entity.draft_model_path,
            draft_max_tokens: entity.draft_max_tokens,
            cache_k: entity.cache_k,
            cache_v: entity.cache_v,
            flash_attn: entity.flash_attn,
            ssd_spill: entity.ssd_spill,
            moe_cache_mib: entity.moe_cache_mib,
            experts_in_ram: entity.experts_in_ram,
            drafting: entity.drafting,
        }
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

    fn service() -> ModelSettingsService {
        ModelSettingsService::new(Arc::new(
            crate::model_settings::MemoryModelSettingsRepository::default(),
        ))
    }

    fn record(path: &str) -> ModelSettingsRecord {
        ModelSettingsRecord {
            model_path: path.to_string(),
            preset: "full".to_string(),
            context_k: 128,
            gpu_layers: "count:33".to_string(),
            threads: 8,
            mlock: true,
            draft_model_path: Some("/models/draft.gguf".to_string()),
            draft_max_tokens: 8,
            cache_k: "q8_0".to_string(),
            cache_v: "q4_0".to_string(),
            flash_attn: true,
            ssd_spill: false,
            moe_cache_mib: 2048,
            experts_in_ram: true,
            drafting: "dflash2".to_string(),
        }
    }

    #[tokio::test]
    async fn save_get_remove_round_trips() {
        let service = service();
        let record = record("/models/a.gguf");
        service.save(&record).await.unwrap();
        assert_eq!(service.get("/models/a.gguf").await.unwrap(), Some(record));
        service.remove("/models/a.gguf").await.unwrap();
        assert_eq!(service.get("/models/a.gguf").await.unwrap(), None);
    }

    #[tokio::test]
    async fn turbo_kv_strings_round_trip_service() {
        let service = service();
        let mut rec = record("/models/turbo.gguf");
        rec.cache_k = "turbo3".to_string();
        rec.cache_v = "turbo4".to_string();
        service.save(&rec).await.expect("save turbo settings");
        let got = service
            .get("/models/turbo.gguf")
            .await
            .expect("get ok")
            .expect("row present");
        assert_eq!(got.cache_k, "turbo3");
        assert_eq!(got.cache_v, "turbo4");
    }

    #[tokio::test]
    async fn prune_drops_rows_with_missing_files() {
        let service = service();
        let mut present = record("/tmp");
        present.model_path = "/tmp".to_string();
        let mut gone = record("/definitely/not/here/model.gguf");
        gone.model_path = "/definitely/not/here/model.gguf".to_string();
        service.save(&present).await.unwrap();
        service.save(&gone).await.unwrap();
        let pruned = service.prune_missing().await.unwrap();
        assert_eq!(pruned, 1);
        assert!(service.get("/tmp").await.unwrap().is_some());
        assert!(service
            .get("/definitely/not/here/model.gguf")
            .await
            .unwrap()
            .is_none());
    }
}

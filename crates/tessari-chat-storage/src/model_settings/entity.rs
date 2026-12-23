//! DB row representations (exact copies of what is stored).

use serde::{Deserialize, Serialize};

/// Stored per-model load-settings row. The key is the absolute model path.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ModelSettingsEntity {
    /// Absolute model file/directory path (the row key).
    pub model_path: String,
    /// Placement preset: `balanced` | `full` | `room`.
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
    /// Let untouched model pages stay on the SSD (memory-map); false keeps
    /// the whole model resident in RAM (`--no-mmap`); W-X4 tiering.
    pub ssd_spill: bool,
    /// GPU cache (MiB) for MoE experts kept in CPU RAM (`--moe-cache-mib`);
    /// 0 = disabled; W-X4 tiering.
    pub moe_cache_mib: u32,
    /// Keep MoE expert tensors in the CPU buffer (--override-tensor); W-X4.
    pub experts_in_ram: bool,
    /// Strata drafter encoding: `mtp` | `dflash2`.
    pub drafting: String,
    /// Last update time (unix millis).
    pub updated_at_millis: i64,
}

impl Default for ModelSettingsEntity {
    fn default() -> Self {
        Self {
            model_path: String::new(),
            preset: "balanced".to_string(),
            context_k: 16,
            gpu_layers: "all".to_string(),
            threads: 0,
            mlock: false,
            draft_model_path: None,
            draft_max_tokens: 3,
            cache_k: "f16".to_string(),
            cache_v: "f16".to_string(),
            flash_attn: false,
            ssd_spill: true,
            moe_cache_mib: 0,
            experts_in_ram: false,
            drafting: "mtp".to_string(),
            updated_at_millis: 0,
        }
    }
}

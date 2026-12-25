//! Cloud provider DB row representation (exact stored record).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use tessari_chat_types::{CloudModelOption, ProtocolFamily, CLOUD_SECRET_MASK};

/// Stored schema version for cloud provider rows.
pub const CLOUD_PROVIDER_SCHEMA_VERSION: u32 = 1;

/// Stored cloud provider row keyed by `id` (`uuid` v4 string).
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct CloudProviderEntity {
    pub id: String,
    pub preset_id: String,
    pub display_name: String,
    pub base_url: String,
    pub api_key: String,
    pub enabled: bool,
    pub protocol_family: ProtocolFamily,
    pub supports_model_listing: bool,
    pub models_cache: Vec<CloudModelOption>,
    pub models_fetched_at_ms: Option<u64>,
    pub custom_headers: BTreeMap<String, String>,
    pub settings_extra: BTreeMap<String, String>,
    pub schema_version: u32,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

impl Default for CloudProviderEntity {
    fn default() -> Self {
        Self {
            id: String::new(),
            preset_id: String::new(),
            display_name: String::new(),
            base_url: String::new(),
            api_key: String::new(),
            enabled: true,
            protocol_family: ProtocolFamily::OpenaiChatCompletions,
            supports_model_listing: true,
            models_cache: Vec::new(),
            models_fetched_at_ms: None,
            custom_headers: BTreeMap::new(),
            settings_extra: BTreeMap::new(),
            schema_version: CLOUD_PROVIDER_SCHEMA_VERSION,
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }
}

impl fmt::Debug for CloudProviderEntity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudProviderEntity")
            .field("id", &self.id)
            .field("preset_id", &self.preset_id)
            .field("display_name", &self.display_name)
            .field("base_url", &self.base_url)
            .field(
                "api_key",
                &if self.api_key.is_empty() {
                    ""
                } else {
                    CLOUD_SECRET_MASK
                },
            )
            .field("enabled", &self.enabled)
            .field("protocol_family", &self.protocol_family)
            .field("supports_model_listing", &self.supports_model_listing)
            .field("models_count", &self.models_cache.len())
            .field(
                "custom_header_keys",
                &self.custom_headers.keys().collect::<Vec<_>>(),
            )
            .field(
                "settings_extra_keys",
                &self.settings_extra.keys().collect::<Vec<_>>(),
            )
            .field("schema_version", &self.schema_version)
            .field("created_at_ms", &self.created_at_ms)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish()
    }
}

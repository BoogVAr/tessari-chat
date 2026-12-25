//! Pure cloud provider bridge DTOs shared by UI store port and `StorageStore`.
//! No GPUI widget code and no storage/infrastructure dependency types.

use tessari_chat_types::{CloudModelOption, ProtocolFamily, CLOUD_SECRET_MASK};

/// Mask placeholder used by the UI layer (never written to DB as a secret).
pub const CLOUD_UI_SECRET_MASK: &str = CLOUD_SECRET_MASK;

/// Persistent non-color data-egress notice rendered on cloud surfaces.
pub fn data_egress_notice_text() -> &'static str {
    "Data egress: prompts, tool outputs and attached files in cloud chats are sent to the selected external provider, unlike local-only execution. Provider API keys are stored locally in the app database and sent only in requests to your configured Base URL."
}

/// Three-state non-color Test connection outcome class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudTestStatus {
    /// Credential verified by upstream 2xx check.
    Verified,
    /// Credential rejected (plain 401 or explicit invalid-key 400 body).
    InvalidKey,
    /// Key validity could not be confirmed (permission scope, 403, 402, 429, timeout, network, format).
    Unverified,
}

/// Typed Test connection bridge result (all strings pre-redacted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudTestResultData {
    /// Outcome class for styling and tests.
    pub status: CloudTestStatus,
    /// Non-color headline (`Key verified`, `Key invalid`, `Not verified: ...`).
    pub status_text: String,
    /// Plain-language detail and next action (no raw key).
    pub detail: String,
}

/// Typed model fetch bridge result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudFetchResultData {
    /// Refreshed masked provider rows.
    pub rows: Vec<CloudProviderRowData>,
    /// Number of models in cache after the call.
    pub model_count: usize,
    /// Whether pagination stopped at the page bound.
    pub pagination_truncated: bool,
    /// Non-color status caption.
    pub status_text: String,
}

/// Masked provider row DTO for UI lists and cards (never holds raw secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudProviderRowData {
    /// Saved row id.
    pub id: String,
    /// Preset id or `custom`.
    pub preset_id: String,
    /// Display name.
    pub display_name: String,
    /// Effective base URL.
    pub base_url: String,
    /// Enabled flag.
    pub enabled: bool,
    /// Wire protocol family.
    pub protocol_family: ProtocolFamily,
    /// Whether live listing is default.
    pub supports_model_listing: bool,
    /// Cached or curated model options.
    pub models: Vec<CloudModelOption>,
    /// Epoch ms of last live fetch (`None` for curated seed).
    pub models_fetched_at_ms: Option<u64>,
    /// Whether a non-empty key is stored.
    pub has_api_key: bool,
    /// Masked indicator (`Some("****")` when a key exists).
    pub api_key_mask: Option<String>,
    /// Masked custom header map (real header names, `****` values).
    pub custom_headers: std::collections::BTreeMap<String, String>,
    /// Non-secret extra settings map.
    pub settings_extra: std::collections::BTreeMap<String, String>,
    /// Non-color status line.
    pub status_text: String,
    /// Non-blocking cleartext warning text when applicable.
    pub cleartext_warning: Option<String>,
    /// Region / preset hint text.
    pub region_hint: String,
}

impl Default for CloudProviderRowData {
    fn default() -> Self {
        Self {
            id: String::new(),
            preset_id: String::new(),
            display_name: String::new(),
            base_url: String::new(),
            enabled: false,
            protocol_family: ProtocolFamily::OpenaiChatCompletions,
            supports_model_listing: true,
            models: Vec::new(),
            models_fetched_at_ms: None,
            has_api_key: false,
            api_key_mask: None,
            custom_headers: std::collections::BTreeMap::new(),
            settings_extra: std::collections::BTreeMap::new(),
            status_text: "Not configured".to_string(),
            cleartext_warning: None,
            region_hint: String::new(),
        }
    }
}

/// Ephemeral edit/create form draft (secret field blank on edit of saved key).
/// `Debug` intentionally omits `api_key` content via custom impl below.
#[derive(Clone, PartialEq, Eq)]
pub struct CloudProviderFormDraft {
    /// Existing row id when editing, `None` for create.
    pub editing_id: Option<String>,
    /// Preset id or `custom`.
    pub preset_id: String,
    /// Display name text.
    pub display_name: String,
    /// Base URL text (visible, never password-masked).
    pub base_url: String,
    /// Secret input buffer (never prefilled from DB with raw key).
    pub api_key: String,
    /// Enabled toggle.
    pub enabled: bool,
    /// Family choice (custom endpoints only).
    pub protocol_family: ProtocolFamily,
    /// Listing toggle (custom endpoints only).
    pub supports_model_listing: bool,
    /// Custom headers text lines (`Name: Value`).
    pub custom_headers_text: String,
    /// Extra non-secret settings text lines (`key=value`).
    pub settings_extra_text: String,
}

impl Default for CloudProviderFormDraft {
    fn default() -> Self {
        Self::for_preset("openrouter")
    }
}

impl CloudProviderFormDraft {
    /// Builds a form draft pre-filled from a preset (`custom` uses empty base URL).
    pub fn for_preset(preset_id: &str) -> Self {
        match tessari_chat_types::cloud_preset(preset_id) {
            Some(p) => Self {
                preset_id: p.id.to_string(),
                display_name: p.display_name.to_string(),
                base_url: p.default_base_url.to_string(),
                enabled: true,
                protocol_family: p.protocol_family,
                supports_model_listing: p.supports_model_listing,
                editing_id: None,
                api_key: String::new(),
                custom_headers_text: String::new(),
                settings_extra_text: String::new(),
            },
            None if preset_id == tessari_chat_types::CUSTOM_PRESET_ID => Self {
                preset_id: preset_id.to_string(),
                display_name: "Custom endpoint".to_string(),
                base_url: String::new(),
                enabled: true,
                protocol_family: ProtocolFamily::OpenaiChatCompletions,
                supports_model_listing: true,
                editing_id: None,
                api_key: String::new(),
                custom_headers_text: String::new(),
                settings_extra_text: String::new(),
            },
            None => Self {
                preset_id: preset_id.to_string(),
                ..Self::default()
            },
        }
    }

    /// Pure form field validation (non-blaming specific field messages).
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.preset_id.trim().is_empty() {
            return Err("Choose a cloud provider preset before saving".to_string());
        }
        Ok(())
    }
}

impl std::fmt::Debug for CloudProviderFormDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudProviderFormDraft")
            .field("editing_id", &self.editing_id)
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
            .field(
                "custom_headers_line_count",
                &self.custom_headers_text.lines().count(),
            )
            .field("settings_extra_text", &self.settings_extra_text)
            .finish()
    }
}

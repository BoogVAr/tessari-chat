//! tessari-chat shared types: typed identifiers and value objects.

mod cloud;
mod cloud_presets;
mod ids;
mod mcp;

pub use cloud::{
    is_loopback_base_url, CloudModelOption, CloudPreset, CloudProviderDraft, CuratedModelSeed,
    KeyCheck, ProtocolFamily, CLOUD_SECRET_MASK, CUSTOM_PRESET_ID,
};
pub use cloud_presets::{cloud_preset, cloud_preset_catalog, CLOUD_FEATURED_PRESETS};
pub use ids::{ChatId, EngineId, MessageId, ProjectId};
pub use mcp::{
    McpAuthMode, McpOAuthTokens, McpServerDraft, McpTransport, OAuthClientConfig, MCP_SECRET_MASK,
};

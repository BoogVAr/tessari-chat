//! tessari-chat shared types: typed identifiers and value objects.

mod ids;
mod mcp;

pub use ids::{ChatId, EngineId, MessageId, ProjectId};
pub use mcp::{
    McpAuthMode, McpOAuthTokens, McpServerDraft, McpTransport, OAuthClientConfig, MCP_SECRET_MASK,
};

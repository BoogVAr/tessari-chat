//! MCP servers domain: server configs persisted in TessariKV behind a service.

mod entity;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod oauth_tokens_tests;
mod repository;
mod service;
mod tessarikv;
#[cfg(test)]
mod tests;

pub(crate) use repository::McpServersRepository;
pub use service::{McpServerRecord, McpServerView, McpServersService};
pub(crate) use tessarikv::TessariKvMcpServersRepository;

pub use tessari_chat_types::{McpAuthMode, McpServerDraft, McpTransport, OAuthClientConfig};

/// Options for the MCP servers keyspace (small metadata payloads).
pub(crate) fn keyspace_options() -> ::tessarikv::KeyspaceOptions {
    ::tessarikv::KeyspaceOptions::point_lookup()
}

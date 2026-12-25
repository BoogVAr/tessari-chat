//! Unified two-variant MCP connection handle over stdio or Streamable HTTP.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;

use super::client::{McpToolCallOutcome, McpToolInfo};
use super::error::McpResult;
use super::http::HttpClient;
use super::stdio::StdioClient;

/// A connected MCP server session over one of the two supported transports.
#[derive(Clone)]
pub enum McpConnection {
    /// Child-process stdio session.
    Stdio(Arc<StdioClient>),
    /// Streamable HTTP session.
    Http(Arc<HttpClient>),
}

impl McpConnection {
    /// Transport kind label (`stdio` or `streamable-http`).
    pub fn transport_kind(&self) -> &'static str {
        match self {
            Self::Stdio(_) => "stdio",
            Self::Http(_) => "streamable-http",
        }
    }

    /// Negotiated protocol version.
    pub fn protocol_version(&self) -> String {
        match self {
            Self::Stdio(c) => c.protocol_version(),
            Self::Http(c) => c.protocol_version(),
        }
    }

    /// Lists tools from the connected server.
    pub async fn list_tools(&self) -> McpResult<Vec<McpToolInfo>> {
        match self {
            Self::Stdio(c) => c.list_tools().await,
            Self::Http(c) => c.list_tools().await,
        }
    }

    /// Calls a tool on the connected server.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
        timeout_budget: Option<Duration>,
        cancel: watch::Receiver<bool>,
    ) -> McpResult<McpToolCallOutcome> {
        match self {
            Self::Stdio(c) => c.call_tool(name, arguments, timeout_budget, cancel).await,
            Self::Http(c) => c.call_tool(name, arguments, timeout_budget, cancel).await,
        }
    }

    /// Closes the session and releases transport resources.
    pub async fn close(&self) -> McpResult<()> {
        match self {
            Self::Stdio(c) => c.close().await,
            Self::Http(c) => c.close().await,
        }
    }
}

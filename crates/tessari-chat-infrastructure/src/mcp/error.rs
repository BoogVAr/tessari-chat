//! Typed errors for the MCP client/host runtime.

use thiserror::Error;

/// Errors surfaced by MCP protocol, transport and pure encoding helpers.
/// Error payloads never carry raw frames, header values, env values or tokens.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum McpError {
    /// External request or probe exceeded its explicit timeout budget.
    #[error("MCP request {method} timed out after {timeout_ms} ms")]
    Timeout {
        /// JSON-RPC method name.
        method: String,
        /// Timeout budget in milliseconds.
        timeout_ms: u64,
    },
    /// Operation cancelled by caller or shutdown.
    #[error("MCP request cancelled")]
    Cancelled,
    /// Connection was closed by caller or local close state.
    #[error("MCP connection closed")]
    Closed,
    /// Child process exited or closed its stdout pipe unexpectedly.
    #[error("MCP server process exited or closed stream")]
    ProcessExited,
    /// Failed to spawn stdio command.
    #[error("failed to spawn MCP stdio command: {reason}")]
    Spawn {
        /// Operating-system error text (never includes env values).
        reason: String,
    },
    /// JSON-RPC error response from server (message already secret-redacted).
    #[error("MCP JSON-RPC error {code}: {message}")]
    Rpc {
        /// JSON-RPC numeric error code.
        code: i64,
        /// Server error message with local secret strings redacted.
        message: String,
        /// `data.supported` protocol versions extracted from typed error data.
        supported_versions: Vec<String>,
    },
    /// Server and client share no supported protocol version for requested era.
    #[error("unsupported MCP protocol version; server supported versions: {supported:?}")]
    UnsupportedProtocolVersion {
        /// Versions reported by server.
        supported: Vec<String>,
    },
    /// Server requested interactive input/elicitation (`InputRequiredResult`).
    #[error("MCP server requested unsupported input/elicitation interaction")]
    UnsupportedInteraction,
    /// Protocol violation (bad JSON, server request on client transport, missing field).
    #[error("MCP protocol error: {reason}")]
    Protocol {
        /// Non-secret protocol reason.
        reason: String,
    },
    /// Message line or SSE buffer exceeded configured size cap.
    #[error("MCP frame size {size} exceeds limit {limit} bytes")]
    FrameTooLarge {
        /// Observed byte size.
        size: usize,
        /// Configured maximum bytes.
        limit: usize,
    },
    /// OAuth client discovery, policy or authorization callback refusal (non-secret reason).
    #[error("MCP OAuth error: {reason}")]
    OAuth {
        /// Non-secret OAuth error reason (never tokens, codes or verifiers).
        reason: String,
    },
    /// HTTP transport-level failure (redirect refused, unexpected status/content-type, connection error).
    #[error("MCP transport error: {reason}")]
    Transport {
        /// Non-secret transport reason (redacted of secret values).
        reason: String,
    },
    /// Invalid caller parameter or URL/resource encoding input.
    #[error("invalid parameter: {reason}")]
    InvalidParameter {
        /// Non-secret validation reason.
        reason: String,
    },
    /// HTTP server requires authentication (401 or OAuth challenge).
    #[error("MCP server requires authentication (HTTP {status})")]
    AuthRequired {
        /// HTTP status code.
        status: u16,
        /// `resource_metadata` URL from WWW-Authenticate if present.
        resource_metadata: Option<String>,
    },
}

/// Result alias for MCP client operations.
pub type McpResult<T> = std::result::Result<T, McpError>;

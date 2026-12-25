//! JSON-RPC 2.0 line framing and `_meta` helpers for MCP transports.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::error::{McpError, McpResult};

/// Maximum JSON-RPC line size in bytes (16 MiB).
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Meta key names defined by MCP 2026-07-28.
pub const META_PROTOCOL_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
pub const META_CLIENT_CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
pub const META_CLIENT_INFO_KEY: &str = "io.modelcontextprotocol/clientInfo";

/// Typed outbound JSON-RPC request envelope.
#[derive(Serialize)]
pub struct OutboundRequest<'a> {
    /// Always `"2.0"`.
    pub jsonrpc: &'static str,
    /// Numeric request id allocated by client.
    pub id: u64,
    /// JSON-RPC method string.
    pub method: &'a str,
    /// Method parameters object (carries `_meta` on modern era).
    pub params: Value,
}

/// Typed outbound JSON-RPC notification envelope (no `id`).
#[derive(Serialize)]
pub struct OutboundNotification<'a> {
    /// Always `"2.0"`.
    pub jsonrpc: &'static str,
    /// Notification method string.
    pub method: &'a str,
    /// Notification params object.
    pub params: Value,
}

/// Decoded incoming JSON-RPC message relevant to an MCP client.
#[derive(Debug)]
pub enum IncomingMessage {
    /// Response to a prior client request.
    Response(JsonRpcResponseMessage),
    /// Server notification (`method`, no `id`).
    Notification(String),
}

/// Decoded JSON-RPC response with numeric request id.
#[derive(Debug)]
pub struct JsonRpcResponseMessage {
    /// Matching request id.
    pub id: u64,
    /// Tool result or typed RPC error.
    pub outcome: McpResult<Value>,
}

#[derive(Deserialize)]
struct RawErrorBody {
    code: i64,
    #[serde(default)]
    message: String,
    #[serde(default)]
    data: Option<Value>,
}

#[derive(Deserialize)]
struct RawEnvelope {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RawErrorBody>,
}

/// Serializes a typed JSON-RPC message as one compact newline-terminated line.
pub fn encode_line<T: Serialize + ?Sized>(value: &T) -> McpResult<Vec<u8>> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| McpError::Protocol {
        reason: "failed to serialize outbound JSON-RPC message".to_string(),
    })?;
    if bytes.len().saturating_add(1) > MAX_FRAME_BYTES {
        return Err(McpError::FrameTooLarge {
            size: bytes.len(),
            limit: MAX_FRAME_BYTES,
        });
    }
    // serde_json::to_vec escapes all control characters incl. newline inside strings,
    // so compact JSON contains zero interior 0x0A bytes by construction.
    bytes.push(b'\n');
    Ok(bytes)
}

/// Decodes one inbound JSON-RPC line (without or with trailing newline).
pub fn decode_incoming(raw: &[u8]) -> McpResult<IncomingMessage> {
    if raw.len() > MAX_FRAME_BYTES {
        return Err(McpError::FrameTooLarge {
            size: raw.len(),
            limit: MAX_FRAME_BYTES,
        });
    }
    let mut slice = raw;
    while let Some((last, rest)) = slice.split_last() {
        if *last == b'\n' || *last == b'\r' {
            slice = rest;
        } else {
            break;
        }
    }
    // Boundary parse of untrusted external frame: dispatch needs id/method/result/error.
    let env: RawEnvelope = serde_json::from_slice(slice).map_err(|_| McpError::Protocol {
        reason: "inbound message is not valid JSON-RPC JSON".to_string(),
    })?;

    if let Some(method) = env.method {
        if env.id.is_some() {
            return Err(McpError::Protocol {
                reason: "unexpected JSON-RPC request from MCP server on client transport"
                    .to_string(),
            });
        }
        return Ok(IncomingMessage::Notification(method));
    }

    if let Some(id_val) = env.id {
        let id = id_val.as_u64().ok_or_else(|| McpError::Protocol {
            reason: "response id must be a non-negative u64 integer".to_string(),
        })?;
        if let Some(err) = env.error {
            let supported_versions = err
                .data
                .as_ref()
                .and_then(|d| d.get("supported"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            return Ok(IncomingMessage::Response(JsonRpcResponseMessage {
                id,
                outcome: Err(McpError::Rpc {
                    code: err.code,
                    message: err.message,
                    supported_versions,
                }),
            }));
        }
        return Ok(IncomingMessage::Response(JsonRpcResponseMessage {
            id,
            outcome: Ok(env.result.unwrap_or(Value::Null)),
        }));
    }

    Err(McpError::Protocol {
        reason: "JSON-RPC frame has neither method nor id".to_string(),
    })
}

/// Inlines required modern `_meta` fields into a `params` object without losing method keys.
pub fn merge_modern_meta(
    params: Value,
    protocol_version: &str,
    client_name: &str,
    client_version: &str,
) -> Value {
    let mut map = match params {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let mut meta = Map::new();
    meta.insert(
        META_PROTOCOL_VERSION_KEY.to_string(),
        Value::String(protocol_version.to_string()),
    );
    meta.insert(
        META_CLIENT_CAPABILITIES_KEY.to_string(),
        Value::Object(Map::new()),
    );
    let mut info = Map::new();
    info.insert("name".to_string(), Value::String(client_name.to_string()));
    info.insert(
        "version".to_string(),
        Value::String(client_version.to_string()),
    );
    meta.insert(META_CLIENT_INFO_KEY.to_string(), Value::Object(info));
    map.insert("_meta".to_string(), Value::Object(meta));
    Value::Object(map)
}

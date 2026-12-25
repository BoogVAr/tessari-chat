//! Modern Streamable HTTP handshake and modern POST request helpers for `HttpClient`.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use serde_json::{Map, Value};
use tokio::sync::watch;

use super::encoding::encode_header_value;
use super::error::{McpError, McpResult};
use super::http::{HttpClient, HttpEra, PostFailure};
use super::http_wire::{send_post, PostWireRequest, RequestControl, WireReply};
use super::jsonrpc::{decode_incoming, merge_modern_meta, IncomingMessage, OutboundRequest};
use super::stdio::{CLIENT_NAME, CLIENT_VERSION, SUPPORTED_MODERN};
use super::stdio_io::redact_secrets;

impl HttpClient {
    pub(super) async fn modern_handshake(
        &self,
        mut version: String,
        allow_legacy_fallback: bool,
    ) -> McpResult<()> {
        for attempt in 0..2_u8 {
            let r = self
                .raw_modern_post(
                    "server/discover",
                    Value::Object(Map::new()),
                    &version,
                    None,
                    &BTreeMap::new(),
                    RequestControl {
                        budget: self.inner.timeouts.request,
                        cancel: watch::channel(false).1,
                    },
                )
                .await;
            match r {
                Ok(result) => {
                    let server_versions: Vec<String> = result
                        .get("supportedVersions")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_else(|| vec![version.clone()]);
                    let picked = SUPPORTED_MODERN
                        .iter()
                        .find(|m| server_versions.iter().any(|sv| sv.as_str() == **m))
                        .map(|m| (*m).to_string());
                    match picked {
                        Some(ver) => {
                            self.set_era(HttpEra::Modern { version: ver });
                            return Ok(());
                        }
                        None => {
                            return Err(McpError::UnsupportedProtocolVersion {
                                supported: server_versions,
                            })
                        }
                    }
                }
                Err(PostFailure::VersionMismatch(supported)) => {
                    let mutual = SUPPORTED_MODERN
                        .iter()
                        .find(|m| supported.iter().any(|sv| sv.as_str() == **m))
                        .map(|m| (*m).to_string());
                    match (mutual, attempt) {
                        (Some(v), 0) => version = v,
                        _ => return Err(McpError::UnsupportedProtocolVersion { supported }),
                    }
                }
                Err(PostFailure::NotModernStatus(_)) => {
                    if allow_legacy_fallback {
                        return self.legacy_initialize(None).await;
                    }
                    return Err(McpError::Transport {
                        reason: "modern handshake rejected with non-modern HTTP error".to_string(),
                    });
                }
                Err(PostFailure::Mcp(e)) => return Err(e),
            }
        }
        Err(McpError::Transport {
            reason: "modern handshake attempts exhausted".to_string(),
        })
    }

    pub(super) async fn raw_modern_post(
        &self,
        method: &str,
        params: Value,
        version: &str,
        mcp_name: Option<&str>,
        extra_headers: &BTreeMap<String, String>,
        control: RequestControl,
    ) -> Result<Value, PostFailure> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err(PostFailure::Mcp(McpError::Closed));
        }
        // Dynamic method params merged with required modern _meta protocol fields at protocol boundary.
        let final_params = merge_modern_meta(params, version, CLIENT_NAME, CLIENT_VERSION);
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let enc = serde_json::to_vec(&OutboundRequest {
            jsonrpc: "2.0",
            id,
            method,
            params: final_params,
        });
        let body_bytes = enc.map_err(|_| {
            PostFailure::Mcp(McpError::Protocol {
                reason: "serialize request failed".to_string(),
            })
        })?;
        let mut headers = self.base_headers(Some(version));
        headers.insert("Mcp-Method".to_string(), method.to_string());
        if let Some(n) = mcp_name {
            headers.insert("Mcp-Name".to_string(), encode_header_value(n));
        }
        for (k, v) in extra_headers {
            headers.insert(k.clone(), v.clone());
        }
        let wire = send_post(PostWireRequest {
            client: &self.inner.client,
            url: &self.inner.url,
            headers,
            body: body_bytes,
            method_label: method,
            expected_id: Some(id),
            control,
            secrets: &self.inner.secrets,
        })
        .await;
        match wire {
            Ok(WireReply::Json { value, .. }) => Ok(value),
            Ok(WireReply::Accepted) => Ok(Value::Null),
            Ok(WireReply::ErrorStatus { status, body, .. }) => {
                classify_modern_status(status, &body, &self.inner.secrets)
            }
            Err(e) => Err(PostFailure::Mcp(e)),
        }
    }
}

pub(super) fn post_failure_to_mcp(e: PostFailure) -> McpError {
    match e {
        PostFailure::Mcp(m) => m,
        PostFailure::NotModernStatus(s) => McpError::Transport {
            reason: format!("unexpected HTTP status {s} on modern request"),
        },
        PostFailure::VersionMismatch(supported) => {
            McpError::UnsupportedProtocolVersion { supported }
        }
    }
}

fn classify_modern_status(
    status: u16,
    body: &[u8],
    secrets: &[String],
) -> Result<Value, PostFailure> {
    if let Ok(IncomingMessage::Response(r)) = decode_incoming(body) {
        if let Err(McpError::Rpc {
            code,
            message,
            supported_versions,
        }) = r.outcome
        {
            if code == -32022 {
                return Err(PostFailure::VersionMismatch(supported_versions));
            }
            // Recognized modern error codes on HTTP 4xx prove modern server -> never fall back.
            if matches!(code, -32020 | -32021 | -32022 | -32602) {
                return Err(PostFailure::Mcp(McpError::Rpc {
                    code,
                    message: redact_secrets(&message, secrets),
                    supported_versions,
                }));
            }
        }
    }
    if (400..500).contains(&status) {
        return Err(PostFailure::NotModernStatus(status));
    }
    Err(PostFailure::Mcp(McpError::Transport {
        reason: format!("unexpected HTTP status {status} on modern request"),
    }))
}

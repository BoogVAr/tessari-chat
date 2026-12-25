//! Internal HTTP POST exchange, JSON/SSE response correlation and secret redaction.

use std::collections::BTreeMap;

use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use tokio::sync::watch;

use super::error::{McpError, McpResult};
use super::jsonrpc::{decode_incoming, IncomingMessage, MAX_FRAME_BYTES};
use super::sse::SseDecoder;
use super::stdio_connect::never_cancelled;
use super::stdio_io::{duration_ms_u64, redact_secrets};

/// Result of a completed HTTP exchange with response headers needed by legacy sessions.
pub(super) enum WireReply {
    Json {
        value: Value,
        session_id: Option<String>,
    },
    Accepted,
    ErrorStatus {
        status: u16,
        body: Vec<u8>,
    },
}

/// Per-call budget and cancellation receiver passed to one HTTP exchange.
#[derive(Clone)]
pub(super) struct RequestControl {
    pub budget: std::time::Duration,
    pub cancel: watch::Receiver<bool>,
}

/// Bundled arguments for one HTTP POST exchange (keeps parameter lists small).
pub(super) struct PostWireRequest<'a> {
    pub client: &'a reqwest::Client,
    pub url: &'a str,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub method_label: &'a str,
    pub expected_id: Option<u64>,
    pub control: RequestControl,
    pub secrets: &'a [String],
}

pub(super) fn build_header_map(pairs: &BTreeMap<String, String>) -> McpResult<HeaderMap> {
    let mut map = HeaderMap::new();
    for (k, v) in pairs {
        let name =
            HeaderName::from_bytes(k.as_bytes()).map_err(|_| McpError::InvalidParameter {
                reason: "invalid custom HTTP header name".to_string(),
            })?;
        let val = HeaderValue::from_str(v).map_err(|_| McpError::InvalidParameter {
            reason: "invalid custom HTTP header value".to_string(),
        })?;
        map.insert(name, val);
    }
    Ok(map)
}

fn extract_quoted_param(value: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = value.find(&needle)? + needle.len();
    let rest = &value[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn response_session_id(headers: &reqwest::header::HeaderMap) -> Option<String> {
    headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn map_rpc_err(err: McpError, secrets: &[String]) -> McpError {
    match err {
        McpError::Rpc {
            code,
            message,
            supported_versions,
        } => McpError::Rpc {
            code,
            message: redact_secrets(&message, secrets),
            supported_versions,
        },
        other => other,
    }
}

fn decode_rpc_body(bytes: &[u8], expected_id: Option<u64>, secrets: &[String]) -> McpResult<Value> {
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(McpError::FrameTooLarge {
            size: bytes.len(),
            limit: MAX_FRAME_BYTES,
        });
    }
    match decode_incoming(bytes) {
        Ok(IncomingMessage::Response(r)) => {
            if let Some(want) = expected_id {
                if r.id != want {
                    return Err(McpError::Protocol {
                        reason: "JSON-RPC response id does not match request id".to_string(),
                    });
                }
            }
            r.outcome.map_err(|e| map_rpc_err(e, secrets))
        }
        Ok(IncomingMessage::Notification(_)) => Err(McpError::Protocol {
            reason: "expected JSON-RPC response, got notification".to_string(),
        }),
        Err(e) => Err(e),
    }
}

async fn exchange_inner(
    req: reqwest::RequestBuilder,
    expected_id: Option<u64>,
    secrets: &[String],
    method_label: &str,
) -> McpResult<WireReply> {
    let resp = req.send().await.map_err(|e| {
        let kind = if e.is_timeout() {
            "request timed out"
        } else if e.is_connect() {
            "connection failed"
        } else {
            "HTTP request failed"
        };
        McpError::Transport {
            reason: kind.to_string(),
        }
    })?;
    let status = resp.status().as_u16();
    let www_authenticate = resp
        .headers()
        .get("www-authenticate")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    if status == 401 || status == 403 {
        let resource_metadata = www_authenticate
            .as_deref()
            .and_then(|w| extract_quoted_param(w, "resource_metadata"))
            .map(|u| redact_secrets(&u, secrets));
        return Err(McpError::AuthRequired {
            status,
            resource_metadata,
        });
    }
    if (300..400).contains(&status) {
        return Err(McpError::Transport {
            reason: format!("unexpected HTTP redirect status {status} refused"),
        });
    }
    let session_id = response_session_id(resp.headers());
    if status == 202 {
        return if expected_id.is_none() {
            Ok(WireReply::Accepted)
        } else {
            Err(McpError::Transport {
                reason: "HTTP 202 for non-notification request".to_string(),
            })
        };
    }
    if status != 200 {
        let bytes = resp.bytes().await.map_err(|_| McpError::Transport {
            reason: format!("HTTP {status} body read failed"),
        })?;
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(McpError::FrameTooLarge {
                size: bytes.len(),
                limit: MAX_FRAME_BYTES,
            });
        }
        return Ok(WireReply::ErrorStatus {
            status,
            body: bytes.to_vec(),
        });
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("application/json") {
        let bytes = resp.bytes().await.map_err(|_| McpError::Transport {
            reason: "JSON response body read failed".to_string(),
        })?;
        let value = decode_rpc_body(&bytes, expected_id, secrets)?;
        return Ok(WireReply::Json { value, session_id });
    }
    if content_type.contains("text/event-stream") {
        let mut stream = resp.bytes_stream();
        let mut decoder = SseDecoder::new();
        while let Some(item) = stream.next().await {
            let chunk = item.map_err(|_| McpError::Transport {
                reason: "SSE stream read failed".to_string(),
            })?;
            let events = decoder.push(&chunk)?;
            for ev in events {
                match decode_incoming(ev.data.as_bytes()) {
                    Ok(IncomingMessage::Response(r)) => {
                        if expected_id == Some(r.id) {
                            return r
                                .outcome
                                .map(|value| WireReply::Json {
                                    value,
                                    session_id: session_id.clone(),
                                })
                                .map_err(|e| map_rpc_err(e, secrets));
                        }
                    }
                    Ok(IncomingMessage::Notification(_)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        let _ = decoder.finish();
        if expected_id.is_none() {
            return Ok(WireReply::Accepted);
        }
        return Err(McpError::Protocol {
            reason: format!("SSE stream ended without response for {method_label}"),
        });
    }
    Err(McpError::Transport {
        reason: format!("unsupported HTTP 200 Content-Type for {method_label}"),
    })
}

pub(super) async fn send_post(req: PostWireRequest<'_>) -> McpResult<WireReply> {
    let hmap = build_header_map(&req.headers)?;
    let http_req = req.client.post(req.url).headers(hmap).body(req.body);
    let fut = exchange_inner(http_req, req.expected_id, req.secrets, req.method_label);
    let budget = req.control.budget;
    tokio::select! {
        biased;
        _ = never_cancelled(req.control.cancel) => Err(McpError::Cancelled),
        res = tokio::time::timeout(budget, fut) => match res {
            Ok(r) => r,
            Err(_) => Err(McpError::Timeout {
                method: req.method_label.to_string(),
                timeout_ms: duration_ms_u64(budget),
            }),
        },
    }
}

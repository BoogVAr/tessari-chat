//! Legacy Streamable HTTP (`2025-11-25`) handshake, session echo and 404 single-flight re-init.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use serde_json::{Map, Value};
use tokio::sync::watch;

use super::error::{McpError, McpResult};
use super::http::{HttpClient, HttpEra};
use super::http_wire::{send_post, PostWireRequest, RequestControl};
use super::jsonrpc::{OutboundNotification, OutboundRequest};
use super::stdio::{CLIENT_NAME, CLIENT_VERSION, DEFAULT_LEGACY_INIT_VERSION, SUPPORTED_LEGACY};
use super::stdio_io::duration_ms_u64;

enum LegacySendError {
    NotFound,
    Mcp(McpError),
}

impl HttpClient {
    pub(super) async fn legacy_initialize(&self, init_version: Option<String>) -> McpResult<()> {
        let want = init_version.unwrap_or_else(|| DEFAULT_LEGACY_INIT_VERSION.to_string());
        let mut info = Map::new();
        info.insert("name".to_string(), Value::String(CLIENT_NAME.to_string()));
        info.insert(
            "version".to_string(),
            Value::String(CLIENT_VERSION.to_string()),
        );
        let mut p = Map::new();
        p.insert(
            "protocolVersion".to_string(),
            Value::String(want.to_string()),
        );
        p.insert("capabilities".to_string(), Value::Object(Map::new()));
        p.insert("clientInfo".to_string(), Value::Object(info));

        // Fresh initialize request never carries prior MCP-Session-Id header.
        let (result, sess) = self
            .send_legacy_once(
                &want,
                None,
                "initialize",
                Value::Object(p),
                false,
                RequestControl {
                    budget: self.inner.timeouts.request,
                    cancel: watch::channel(false).1,
                },
            )
            .await
            .map_err(legacy_not_found_err)?;
        let pv = result
            .get("protocolVersion")
            .and_then(Value::as_str)
            .ok_or_else(|| McpError::Protocol {
                reason: "InitializeResult missing protocolVersion".to_string(),
            })?;
        if !SUPPORTED_LEGACY.contains(&pv) {
            return Err(McpError::UnsupportedProtocolVersion {
                supported: vec![pv.to_string()],
            });
        }
        self.set_era(HttpEra::Legacy {
            version: pv.to_string(),
            session_id: sess.clone(),
        });
        self.send_legacy_once(
            pv,
            sess,
            "notifications/initialized",
            Value::Object(Map::new()),
            true,
            RequestControl {
                budget: self.inner.timeouts.request,
                cancel: watch::channel(false).1,
            },
        )
        .await
        .map_err(legacy_not_found_err)?;
        Ok(())
    }

    pub(super) async fn legacy_request(
        &self,
        method: &str,
        params: Value,
        control: RequestControl,
    ) -> McpResult<Value> {
        let budget = control.budget;
        let fut = async {
            let (version, sess) = match self.current_era() {
                HttpEra::Legacy {
                    version,
                    session_id,
                } => (version, session_id),
                HttpEra::Modern { .. } => {
                    return Err(McpError::Protocol {
                        reason: "legacy request on modern era".to_string(),
                    });
                }
            };
            match self
                .send_legacy_once(
                    &version,
                    sess.clone(),
                    method,
                    params.clone(),
                    false,
                    control.clone(),
                )
                .await
            {
                Ok((v, _)) => return Ok(v),
                Err(LegacySendError::Mcp(e)) => return Err(e),
                Err(LegacySendError::NotFound) => {}
            }

            // Single-flight re-init: lock ONLY guards re-init coordination, never normal requests.
            // Dropping the guard BEFORE the retry POST keeps concurrent callers parallel; tasks arriving
            // after another task re-initialized see the changed session id and skip initialize.
            {
                let _guard = self.inner.reinit_lock.lock().await;
                let still_same = match self.current_era() {
                    HttpEra::Legacy { session_id, .. } => session_id == sess,
                    HttpEra::Modern { .. } => false,
                };
                if still_same {
                    self.legacy_initialize(None).await?;
                }
            }

            let (new_ver, new_sess) = match self.current_era() {
                HttpEra::Legacy {
                    version,
                    session_id,
                } => (version, session_id),
                HttpEra::Modern { .. } => {
                    return Err(McpError::Protocol {
                        reason: "legacy session lost era".to_string(),
                    });
                }
            };
            match self
                .send_legacy_once(&new_ver, new_sess, method, params, false, control)
                .await
            {
                Ok((v, _)) => Ok(v),
                Err(LegacySendError::NotFound) => Err(McpError::Transport {
                    reason: "legacy session still not found after single re-initialize".to_string(),
                }),
                Err(LegacySendError::Mcp(e)) => Err(e),
            }
        };
        tokio::time::timeout(budget.saturating_add(self.inner.timeouts.request), fut)
            .await
            .map_err(|_| McpError::Timeout {
                method: method.to_string(),
                timeout_ms: duration_ms_u64(budget),
            })?
    }

    async fn send_legacy_once(
        &self,
        version: &str,
        session_id: Option<String>,
        method: &str,
        params: Value,
        is_notification: bool,
        control: RequestControl,
    ) -> Result<(Value, Option<String>), LegacySendError> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err(LegacySendError::Mcp(McpError::Closed));
        }
        let (body_bytes, expected_id) = if is_notification {
            let enc = serde_json::to_vec(&OutboundNotification {
                jsonrpc: "2.0",
                method,
                params,
            })
            .map_err(|_| {
                LegacySendError::Mcp(McpError::Protocol {
                    reason: "serialize notification failed".to_string(),
                })
            })?;
            (enc, None)
        } else {
            let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
            let enc = serde_json::to_vec(&OutboundRequest {
                jsonrpc: "2.0",
                id,
                method,
                params,
            })
            .map_err(|_| {
                LegacySendError::Mcp(McpError::Protocol {
                    reason: "serialize request failed".to_string(),
                })
            })?;
            (enc, Some(id))
        };
        let mut headers: BTreeMap<String, String> = self.base_headers(Some(version));
        if let Some(sid) = session_id {
            headers.insert("MCP-Session-Id".to_string(), sid);
        }
        let wire = send_post(PostWireRequest {
            client: &self.inner.client,
            url: &self.inner.url,
            headers,
            body: body_bytes,
            method_label: method,
            expected_id,
            control: control.clone(),
            secrets: &self.inner.secrets,
        })
        .await;
        match wire {
            Ok(super::http_wire::WireReply::Json { value, session_id }) => Ok((value, session_id)),
            Ok(super::http_wire::WireReply::Accepted) => Ok((Value::Null, None)),
            Ok(super::http_wire::WireReply::ErrorStatus { status: 404, .. }) => {
                Err(LegacySendError::NotFound)
            }
            Ok(super::http_wire::WireReply::ErrorStatus { status, .. }) => {
                Err(LegacySendError::Mcp(McpError::Transport {
                    reason: format!("legacy HTTP request returned status {status}"),
                }))
            }
            Err(e) => Err(LegacySendError::Mcp(e)),
        }
    }
}

fn legacy_not_found_err(e: LegacySendError) -> McpError {
    match e {
        LegacySendError::NotFound => McpError::Transport {
            reason: "legacy handshake HTTP 404".to_string(),
        },
        LegacySendError::Mcp(m) => m,
    }
}

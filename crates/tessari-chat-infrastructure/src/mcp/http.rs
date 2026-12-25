//! Streamable HTTP dual-era MCP client (`2026-07-28` stateless and `2025-11-25` session legacy).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::watch;

use super::client::{parse_tools_page, shape_tool_call_result, McpToolCallOutcome, McpToolInfo};
use super::error::{McpError, McpResult};
use super::headers::{mirror_x_mcp_headers, validate_x_mcp_headers};
use super::http_wire::{build_header_map, RequestControl};
use super::stdio::DEFAULT_LEGACY_INIT_VERSION;

const MAX_LIST_PAGES: usize = 20;
const MAX_LIST_TOOLS: usize = 500;

/// Timeout budgets for Streamable HTTP requests, `tools/list` pages and `tools/call`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpTimeouts {
    /// Handshake and notification budget.
    pub request: Duration,
    /// Per-page `tools/list` budget.
    pub list: Duration,
    /// Default `tools/call` budget (overridable per call).
    pub call: Duration,
}

impl Default for HttpTimeouts {
    fn default() -> Self {
        Self {
            request: Duration::from_secs(15),
            list: Duration::from_secs(15),
            call: Duration::from_secs(60),
        }
    }
}

/// Connection parameters for a Streamable HTTP MCP endpoint.
#[derive(Clone)]
pub struct HttpConnectSpec {
    /// Full MCP endpoint URL (`http://` or `https://`, no userinfo).
    pub url: String,
    /// Static custom headers (e.g. `Authorization`, `X-Custom`) sent on requests.
    pub headers: BTreeMap<String, String>,
    /// Additional secret strings redacted from server error messages.
    pub secrets: Vec<String>,
    /// Era selector: `auto` | `legacy` | `2026-07-28`.
    pub protocol: String,
}

impl std::fmt::Debug for HttpConnectSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpConnectSpec")
            .field("url", &self.url)
            .field("header_keys", &self.headers.keys().collect::<Vec<_>>())
            .field("protocol", &self.protocol)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub(super) enum HttpEra {
    Modern {
        version: String,
    },
    Legacy {
        version: String,
        session_id: Option<String>,
    },
}

pub(super) enum PostFailure {
    Mcp(McpError),
    NotModernStatus(u16),
    VersionMismatch(Vec<String>),
}

pub(super) struct HttpInner {
    pub(super) url: String,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) secrets: Vec<String>,
    pub(super) client: reqwest::Client,
    pub(super) timeouts: HttpTimeouts,
    pub(super) era: StdMutex<HttpEra>,
    pub(super) closed: AtomicBool,
    pub(super) next_id: AtomicU64,
    // Dedicated single-flight mutex ONLY for legacy 404 re-initialize; never used on normal request path.
    pub(super) reinit_lock: tokio::sync::Mutex<()>,
    // bgv-allow(shared-map-lock): sync-only tool schema cache insert/clone, guard dropped before any .await
    pub(super) tool_schemas: StdMutex<std::collections::HashMap<String, Value>>,
}

impl std::fmt::Debug for HttpInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpInner")
            .field("url", &self.url)
            .field("header_keys", &self.headers.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// A connected Streamable HTTP MCP client (clonable handle over shared session state).
#[derive(Clone)]
pub struct HttpClient {
    pub(super) inner: Arc<HttpInner>,
}

impl std::fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.fmt(f)
    }
}

impl HttpClient {
    /// Connects over Streamable HTTP using `spec.protocol` era policy (`auto` modern-first with fallback).
    pub async fn connect(spec: HttpConnectSpec, timeouts: HttpTimeouts) -> McpResult<Self> {
        if !matches!(spec.protocol.as_str(), "auto" | "legacy" | "2026-07-28") {
            return Err(McpError::InvalidParameter {
                reason: "protocol must be auto, legacy or 2026-07-28".to_string(),
            });
        }
        let parsed = reqwest::Url::parse(&spec.url).map_err(|_| McpError::InvalidParameter {
            reason: "MCP endpoint URL is not a valid absolute URL".to_string(),
        })?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(McpError::InvalidParameter {
                reason: "MCP endpoint URL must be http/https without userinfo".to_string(),
            });
        }
        let _ = build_header_map(&spec.headers)?;
        let http_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| McpError::Transport {
                reason: "failed to build HTTP client".to_string(),
            })?;

        let mut secrets = spec.secrets;
        for v in spec.headers.values() {
            if v.chars().count() >= 4 {
                secrets.push(v.clone());
            }
        }
        let client = Self {
            inner: Arc::new(HttpInner {
                url: spec.url,
                headers: spec.headers,
                secrets,
                client: http_client,
                timeouts,
                era: StdMutex::new(HttpEra::Legacy {
                    version: DEFAULT_LEGACY_INIT_VERSION.to_string(),
                    session_id: None,
                }),
                closed: AtomicBool::new(false),
                next_id: AtomicU64::new(1),
                reinit_lock: tokio::sync::Mutex::new(()),
                tool_schemas: StdMutex::new(std::collections::HashMap::new()),
            }),
        };

        match spec.protocol.as_str() {
            "legacy" => client.legacy_initialize(None).await?,
            "2026-07-28" => {
                client
                    .modern_handshake("2026-07-28".to_string(), false)
                    .await?
            }
            _ => {
                client
                    .modern_handshake("2026-07-28".to_string(), true)
                    .await?
            }
        }
        Ok(client)
    }

    /// Negotiated protocol version.
    pub fn protocol_version(&self) -> String {
        match self.current_era() {
            HttpEra::Modern { version } | HttpEra::Legacy { version, .. } => version,
        }
    }

    /// Whether negotiated era is modern (`2026-07-28` per-request metadata).
    pub fn is_modern(&self) -> bool {
        matches!(self.current_era(), HttpEra::Modern { .. })
    }

    pub(super) fn current_era(&self) -> HttpEra {
        match self.inner.era.lock() {
            Ok(g) => g.clone(),
            Err(e) => e.into_inner().clone(),
        }
    }

    pub(super) fn set_era(&self, era: HttpEra) {
        match self.inner.era.lock() {
            Ok(mut g) => *g = era,
            Err(e) => *e.into_inner() = era,
        }
    }

    pub(super) fn base_headers(&self, version: Option<&str>) -> BTreeMap<String, String> {
        let mut h = self.inner.headers.clone();
        h.insert("Content-Type".to_string(), "application/json".to_string());
        h.insert(
            "Accept".to_string(),
            "application/json, text/event-stream".to_string(),
        );
        if let Some(v) = version {
            h.insert("MCP-Protocol-Version".to_string(), v.to_string());
        }
        h
    }

    async fn raw_request_era(
        &self,
        method: &str,
        params: Value,
        mcp_name: Option<&str>,
        budget: Duration,
        cancel: watch::Receiver<bool>,
        extra: &BTreeMap<String, String>,
    ) -> McpResult<Value> {
        match self.current_era() {
            HttpEra::Modern { version } => self
                .raw_modern_post(
                    method,
                    params,
                    &version,
                    mcp_name,
                    extra,
                    RequestControl { budget, cancel },
                )
                .await
                .map_err(super::http_modern::post_failure_to_mcp),
            HttpEra::Legacy { .. } => {
                self.legacy_request(method, params, RequestControl { budget, cancel })
                    .await
            }
        }
    }

    /// Lists tools with bounded pagination and HTTP `x-mcp-header` schema exclusion.
    pub async fn list_tools(&self) -> McpResult<Vec<McpToolInfo>> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err(McpError::Closed);
        }
        let mut out: Vec<McpToolInfo> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let mut p = Map::new();
            if let Some(c) = &cursor {
                p.insert("cursor".to_string(), Value::String(c.clone()));
            }
            let res = self
                .raw_request_era(
                    "tools/list",
                    Value::Object(p),
                    None,
                    self.inner.timeouts.list,
                    watch::channel(false).1,
                    &BTreeMap::new(),
                )
                .await?;
            let (page, next) = parse_tools_page(&res)?;
            for t in page {
                match validate_x_mcp_headers(&t.input_schema) {
                    Ok(()) => out.push(t),
                    Err(reason) => {
                        tracing::warn!(tool = %t.name, reason = %reason, "excluding MCP tool with invalid x-mcp-header schema on Streamable HTTP");
                    }
                }
            }
            if out.len() >= MAX_LIST_TOOLS {
                out.truncate(MAX_LIST_TOOLS);
                break;
            }
            match next {
                Some(n) if cursor.as_deref() != Some(n.as_str()) => cursor = Some(n),
                _ => break,
            }
        }
        if let Ok(mut g) = self.inner.tool_schemas.lock() {
            for t in &out {
                g.insert(t.name.clone(), t.input_schema.clone());
            }
        }
        Ok(out)
    }

    /// Calls a tool, mirroring `x-mcp-header` arguments on modern HTTP requests.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
        timeout_budget: Option<Duration>,
        cancel: watch::Receiver<bool>,
    ) -> McpResult<McpToolCallOutcome> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return Err(McpError::Closed);
        }
        let mut extra = BTreeMap::new();
        if self.is_modern() {
            let schema = self
                .inner
                .tool_schemas
                .lock()
                .ok()
                .and_then(|g| g.get(name).cloned());
            if let Some(schema) = schema {
                let mirrored = mirror_x_mcp_headers(&schema, &arguments)
                    .map_err(|reason| McpError::InvalidParameter { reason })?;
                for (k, v) in mirrored {
                    extra.insert(k, v);
                }
            }
        }
        let mut p = Map::new();
        p.insert("name".to_string(), Value::String(name.to_string()));
        if !arguments.is_null() {
            // Dynamic tool arguments JSON (caller tool schema shape; M31 dynamic allowance).
            p.insert("arguments".to_string(), arguments);
        }
        let budget = timeout_budget.unwrap_or(self.inner.timeouts.call);
        let res = self
            .raw_request_era(
                "tools/call",
                Value::Object(p),
                Some(name),
                budget,
                cancel,
                &extra,
            )
            .await?;
        shape_tool_call_result(&res)
    }

    /// Graceful close: for legacy sessions sends HTTP DELETE with `MCP-Session-Id`, tolerating 405.
    pub async fn close(&self) -> McpResult<()> {
        if self.inner.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        if let HttpEra::Legacy {
            version,
            session_id: Some(sid),
        } = self.current_era()
        {
            let mut h = self.inner.headers.clone();
            h.insert("MCP-Protocol-Version".to_string(), version);
            h.insert("MCP-Session-Id".to_string(), sid);
            if let Ok(hmap) = build_header_map(&h) {
                let fut = self
                    .inner
                    .client
                    .delete(&self.inner.url)
                    .headers(hmap)
                    .send();
                let _ = tokio::time::timeout(self.inner.timeouts.request, fut).await;
            }
        }
        Ok(())
    }
}

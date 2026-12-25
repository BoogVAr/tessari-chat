//! MCP servers domain service (validation, unique names, masked views).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use tessari_chat_types::{
    McpAuthMode, McpOAuthTokens, McpServerDraft, McpTransport, OAuthClientConfig, MCP_SECRET_MASK,
};

use super::entity::{McpServerEntity, OAuthTokens, MCP_SERVER_SCHEMA_VERSION};
use super::repository::McpServersRepository;
use crate::Result;

/// Unmasked internal config record used by connection runtime and export.
/// `Debug` is manually redacted and `Serialize` is intentionally not derived
/// so accidental serialization to UI/logs cannot leak secrets.
#[derive(Clone, PartialEq, Eq)]
pub struct McpServerRecord {
    /// Row identifier (`uuid` v4 string).
    pub id: String,
    /// Unique non-empty server name.
    pub name: String,
    /// Transport kind (`stdio` or `http`).
    pub transport: McpTransport,
    /// Executable command for `stdio`.
    pub command: Option<String>,
    /// Verbatim argv items.
    pub args: Vec<String>,
    /// Working directory override.
    pub cwd: Option<String>,
    /// Environment variables (secrets inside).
    pub env: BTreeMap<String, String>,
    /// Remote URL for `http`.
    pub url: Option<String>,
    /// Static HTTP headers (secrets inside).
    pub headers: BTreeMap<String, String>,
    /// Enabled flag for connect policy.
    pub enabled: bool,
    /// Auth mode.
    pub auth_mode: McpAuthMode,
    /// OAuth client config (with real `client_secret` when set).
    pub oauth_config: OAuthClientConfig,
    /// Protocol era selector (`auto` | `legacy` | `2026-07-28`).
    pub protocol: String,
    /// Tool call timeout override (ms).
    pub timeout_ms: Option<u64>,
    /// Schema version of stored record.
    pub schema_version: u32,
    /// Creation timestamp (unix ms).
    pub created_at_ms: u64,
    /// Last update timestamp (unix ms).
    pub updated_at_ms: u64,
}

impl McpServerRecord {
    /// Converts internal config record to a `McpServerDraft` (never carries OAuth tokens).
    pub fn to_draft(&self) -> McpServerDraft {
        McpServerDraft {
            name: self.name.clone(),
            transport: self.transport,
            command: self.command.clone(),
            args: self.args.clone(),
            cwd: self.cwd.clone(),
            env: self.env.clone(),
            url: self.url.clone(),
            headers: self.headers.clone(),
            enabled: self.enabled,
            auth_mode: self.auth_mode,
            oauth_config: self.oauth_config.clone(),
            protocol: self.protocol.clone(),
            timeout_ms: self.timeout_ms,
        }
    }
}

impl std::fmt::Debug for McpServerRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServerRecord")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("transport", &self.transport)
            .field("command", &self.command)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .field("url", &self.url)
            .field("header_keys", &self.headers.keys().collect::<Vec<_>>())
            .field("enabled", &self.enabled)
            .field("auth_mode", &self.auth_mode)
            .field("oauth_config", &self.oauth_config)
            .field("protocol", &self.protocol)
            .field("timeout_ms", &self.timeout_ms)
            .field("schema_version", &self.schema_version)
            .field("created_at_ms", &self.created_at_ms)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish()
    }
}

/// Public masked DTO for UI lists and JSON assertions: never holds raw secret
/// values or OAuth token material.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct McpServerView {
    /// Row identifier.
    pub id: String,
    /// Unique server name.
    pub name: String,
    /// Transport kind.
    pub transport: McpTransport,
    /// Command (non-secret).
    pub command: Option<String>,
    /// Arguments (non-secret).
    pub args: Vec<String>,
    /// Working directory (non-secret).
    pub cwd: Option<String>,
    /// Env keys mapped to `"****"`.
    pub env: BTreeMap<String, String>,
    /// Remote URL (non-secret config).
    pub url: Option<String>,
    /// Header keys mapped to `"****"`.
    pub headers: BTreeMap<String, String>,
    /// Enabled flag.
    pub enabled: bool,
    /// Auth mode.
    pub auth_mode: McpAuthMode,
    /// OAuth config with `client_secret` replaced by `"****"`.
    pub oauth_config: OAuthClientConfig,
    /// Protocol era selector.
    pub protocol: String,
    /// Timeout override (ms).
    pub timeout_ms: Option<u64>,
    /// Schema version.
    pub schema_version: u32,
    /// Creation timestamp (unix ms).
    pub created_at_ms: u64,
    /// Update timestamp (unix ms).
    pub updated_at_ms: u64,
    /// Whether OAuth tokens are stored (token strings never exposed).
    pub has_oauth_tokens: bool,
}

/// MCP servers domain operations.
#[derive(Clone)]
pub struct McpServersService {
    repository: Arc<dyn McpServersRepository>,
    // bgv-allow(shared-map-lock): process-local write gate serializing
    // check-name-then-save across clones so concurrent create/update cannot
    // insert duplicate names without changing DB-wide transaction flags.
    write_gate: Arc<tokio::sync::Mutex<()>>,
}

fn validate_draft(draft: &McpServerDraft) -> Result<String> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(crate::Error::Validation(
            "mcp_servers.name: name must be non-empty".to_string(),
        ));
    }
    if name.chars().count() > 128 || name.chars().any(char::is_control) {
        return Err(crate::Error::Validation(
            "mcp_servers.name: name must be at most 128 chars without control characters"
                .to_string(),
        ));
    }
    match draft.transport {
        McpTransport::Stdio => {
            if draft
                .command
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Err(crate::Error::Validation(
                    "mcp_servers.command: command must be non-empty for stdio transport"
                        .to_string(),
                ));
            }
        }
        McpTransport::Http => {
            let url = draft.url.as_deref().map(str::trim).unwrap_or("");
            let scheme_ok = url.starts_with("https://") || url.starts_with("http://");
            let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or("");
            if !scheme_ok || after_scheme.is_empty() || url.chars().any(char::is_whitespace) {
                return Err(crate::Error::Validation(
                    "mcp_servers.url: url must be a non-empty http:// or https:// URL for http transport"
                        .to_string(),
                ));
            }
        }
    }
    if !matches!(draft.protocol.as_str(), "auto" | "legacy" | "2026-07-28") {
        return Err(crate::Error::Validation(
            "mcp_servers.protocol: expected one of auto, legacy, 2026-07-28".to_string(),
        ));
    }
    if draft.timeout_ms == Some(0) {
        return Err(crate::Error::Validation(
            "mcp_servers.timeout_ms: timeout_ms must be positive when set".to_string(),
        ));
    }
    if draft.oauth_config.callback_port == Some(0) {
        return Err(crate::Error::Validation(
            "mcp_servers.oauth_config.callback_port: port must be in 1..=65535".to_string(),
        ));
    }
    Ok(name.to_string())
}

fn entity_from_draft(
    id: String,
    draft: &McpServerDraft,
    clean_name: String,
    created_at_ms: u64,
    updated_at_ms: u64,
    oauth_tokens: Option<OAuthTokens>,
) -> McpServerEntity {
    McpServerEntity {
        id,
        name: clean_name,
        transport: draft.transport,
        command: draft.command.as_ref().map(|c| c.trim().to_string()),
        args: draft.args.clone(),
        cwd: draft.cwd.clone(),
        env: draft.env.clone(),
        url: draft.url.as_ref().map(|u| u.trim().to_string()),
        headers: draft.headers.clone(),
        enabled: draft.enabled,
        auth_mode: draft.auth_mode,
        oauth_config: draft.oauth_config.clone(),
        protocol: draft.protocol.clone(),
        timeout_ms: draft.timeout_ms,
        schema_version: MCP_SERVER_SCHEMA_VERSION,
        created_at_ms,
        updated_at_ms,
        oauth_tokens,
    }
}

fn mask_values(map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    map.keys()
        .map(|k| (k.clone(), MCP_SECRET_MASK.to_string()))
        .collect()
}

fn to_view(entity: &McpServerEntity) -> McpServerView {
    let mut oauth = entity.oauth_config.clone();
    if oauth.client_secret.is_some() {
        oauth.client_secret = Some(MCP_SECRET_MASK.to_string());
    }
    McpServerView {
        id: entity.id.clone(),
        name: entity.name.clone(),
        transport: entity.transport,
        command: entity.command.clone(),
        args: entity.args.clone(),
        cwd: entity.cwd.clone(),
        env: mask_values(&entity.env),
        url: entity.url.clone(),
        headers: mask_values(&entity.headers),
        enabled: entity.enabled,
        auth_mode: entity.auth_mode,
        oauth_config: oauth,
        protocol: entity.protocol.clone(),
        timeout_ms: entity.timeout_ms,
        schema_version: entity.schema_version,
        created_at_ms: entity.created_at_ms,
        updated_at_ms: entity.updated_at_ms,
        has_oauth_tokens: entity.oauth_tokens.is_some(),
    }
}

fn to_record(entity: McpServerEntity) -> McpServerRecord {
    McpServerRecord {
        id: entity.id,
        name: entity.name,
        transport: entity.transport,
        command: entity.command,
        args: entity.args,
        cwd: entity.cwd,
        env: entity.env,
        url: entity.url,
        headers: entity.headers,
        enabled: entity.enabled,
        auth_mode: entity.auth_mode,
        oauth_config: entity.oauth_config,
        protocol: entity.protocol,
        timeout_ms: entity.timeout_ms,
        schema_version: entity.schema_version,
        created_at_ms: entity.created_at_ms,
        updated_at_ms: entity.updated_at_ms,
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

impl McpServersService {
    /// Crate-internal constructor (aggregate assembles repositories).
    pub(crate) fn new(repository: Arc<dyn McpServersRepository>) -> Self {
        Self {
            repository,
            write_gate: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    async fn ensure_unique_name(&self, clean_name: &str, self_id: Option<&str>) -> Result<()> {
        let rows = self.repository.list().await?;
        if rows
            .iter()
            .any(|r| r.name == clean_name && Some(r.id.as_str()) != self_id)
        {
            return Err(crate::Error::Conflict(format!(
                "mcp_servers.name: server name '{clean_name}' already exists"
            )));
        }
        Ok(())
    }

    /// Creates a new MCP server config (refuses duplicate `name`).
    pub async fn create(&self, draft: McpServerDraft) -> Result<McpServerView> {
        let _write_guard = self.write_gate.lock().await;
        let clean_name = validate_draft(&draft)?;
        self.ensure_unique_name(&clean_name, None).await?;
        let now = now_millis();
        let entity = entity_from_draft(
            uuid::Uuid::new_v4().to_string(),
            &draft,
            clean_name,
            now,
            now,
            None,
        );
        self.repository.save(&entity).await?;
        Ok(to_view(&entity))
    }

    /// Updates an existing server by `id`, preserving creation time and tokens.
    pub async fn update(&self, id: &str, draft: McpServerDraft) -> Result<McpServerView> {
        let _write_guard = self.write_gate.lock().await;
        let existing =
            self.repository.get(id).await?.ok_or_else(|| {
                crate::Error::NotFound(format!("mcp_servers.id: no server '{id}'"))
            })?;
        let clean_name = validate_draft(&draft)?;
        self.ensure_unique_name(&clean_name, Some(id)).await?;
        let updated_at = now_millis().max(existing.updated_at_ms);
        let entity = entity_from_draft(
            existing.id.clone(),
            &draft,
            clean_name,
            existing.created_at_ms,
            updated_at,
            existing.oauth_tokens,
        );
        self.repository.save(&entity).await?;
        Ok(to_view(&entity))
    }

    /// Deletes a server by `id` (idempotent when absent).
    pub async fn delete(&self, id: &str) -> Result<()> {
        self.repository.delete(id).await
    }

    /// Loads one masked view by `id`.
    pub async fn get(&self, id: &str) -> Result<Option<McpServerView>> {
        Ok(self.repository.get(id).await?.as_ref().map(to_view))
    }

    /// Lists masked views sorted by `name` ascending.
    pub async fn list(&self) -> Result<Vec<McpServerView>> {
        let mut views: Vec<McpServerView> =
            self.repository.list().await?.iter().map(to_view).collect();
        views.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        Ok(views)
    }

    /// Loads unmasked internal record by `id` for connection runtime.
    pub async fn get_record(&self, id: &str) -> Result<Option<McpServerRecord>> {
        Ok(self.repository.get(id).await?.map(to_record))
    }

    /// Lists unmasked internal records sorted by `name` for connect/export.
    pub async fn list_records(&self) -> Result<Vec<McpServerRecord>> {
        let mut records: Vec<McpServerRecord> = self
            .repository
            .list()
            .await?
            .into_iter()
            .map(to_record)
            .collect();
        records.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        Ok(records)
    }

    /// Atomically upserts imported server configs by `name`: validates the whole
    /// batch before any write, writes in one engine `WriteBatch`, never deletes
    /// servers absent from the import and preserves ids and OAuth tokens of updated rows.
    pub async fn upsert_import_batch(
        &self,
        drafts: Vec<McpServerDraft>,
    ) -> Result<Vec<McpServerView>> {
        let _write_guard = self.write_gate.lock().await;
        if drafts.is_empty() {
            return Ok(Vec::new());
        }
        let mut clean_names = Vec::with_capacity(drafts.len());
        let mut seen_in_batch = std::collections::BTreeSet::new();
        for draft in &drafts {
            let clean = validate_draft(draft)?;
            if !seen_in_batch.insert(clean.clone()) {
                return Err(crate::Error::Validation(format!(
                    "mcp_servers.name: duplicate name '{clean}' inside import batch"
                )));
            }
            clean_names.push(clean);
        }

        let existing = self.repository.list().await?;
        let by_name: std::collections::BTreeMap<String, McpServerEntity> =
            existing.into_iter().map(|e| (e.name.clone(), e)).collect();
        let now = now_millis();
        let mut entities = Vec::with_capacity(drafts.len());
        for (draft, clean_name) in drafts.iter().zip(clean_names) {
            let entity = match by_name.get(&clean_name) {
                Some(old) => entity_from_draft(
                    old.id.clone(),
                    draft,
                    clean_name,
                    old.created_at_ms,
                    now.max(old.updated_at_ms),
                    old.oauth_tokens.clone(),
                ),
                None => entity_from_draft(
                    uuid::Uuid::new_v4().to_string(),
                    draft,
                    clean_name,
                    now,
                    now,
                    None,
                ),
            };
            entities.push(entity);
        }
        self.repository.save_batch(&entities).await?;
        Ok(entities.iter().map(to_view).collect())
    }

    /// Test-only seed helper for OAuth tokens on the real repository path.
    #[cfg(test)]
    pub(crate) async fn save_entity_raw(&self, entity: McpServerEntity) -> Result<()> {
        self.repository.save(&entity).await
    }

    /// Test-only load helper for verifying stored entity fields directly.
    #[cfg(test)]
    pub(crate) async fn get_entity_raw(&self, id: &str) -> Result<Option<McpServerEntity>> {
        self.repository.get(id).await
    }
    /// Reads stored OAuth tokens for internal connection runtime use only (never UI DTOs).
    pub async fn get_oauth_tokens(&self, id: &str) -> Result<Option<McpOAuthTokens>> {
        let entity = self.repository.get(id).await?;
        Ok(entity.and_then(|e| {
            e.oauth_tokens.map(|t| McpOAuthTokens {
                access_token: t.access_token,
                refresh_token: t.refresh_token,
                expires_at_ms: t.expires_at_ms,
                resource: t.resource,
                issuer: t.issuer,
                client_id: t.client_id,
            })
        }))
    }

    /// Persists or clears (`None`) OAuth tokens for a server without changing UI config fields.
    pub async fn set_oauth_tokens(&self, id: &str, tokens: Option<McpOAuthTokens>) -> Result<()> {
        let _write_guard = self.write_gate.lock().await;
        let mut entity = self
            .repository
            .get(id)
            .await?
            .ok_or_else(|| crate::Error::NotFound("mcp server not found".to_string()))?;
        entity.oauth_tokens = tokens.map(|t| OAuthTokens {
            access_token: t.access_token,
            refresh_token: t.refresh_token,
            expires_at_ms: t.expires_at_ms,
            resource: t.resource,
            issuer: t.issuer,
            client_id: t.client_id,
        });
        self.repository.save(&entity).await
    }
}

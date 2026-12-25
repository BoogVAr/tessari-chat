//! Pure mapping and secret-preserving merge helpers between storage MCP types and UI DTOs.

use std::collections::BTreeMap;

use crate::mcp_manager::McpManager;
use tessari_chat_storage::mcp_servers::{McpServerRecord, McpServerView, McpServersService};
use tessari_chat_types::{McpServerDraft, McpTransport, OAuthClientConfig, MCP_SECRET_MASK};
use tessari_chat_ui::mcp_state::{
    parse_env_lines, parse_header_lines, McpFormDraft, McpServerRowData, MCP_UI_SECRET_MASK,
};
use tessari_chat_ui::mcp_state::{summarize_mcp_rows, McpTestReport, McpTestTarget};

use crate::mcp_manager::{McpHealthState, McpServerHealth};

pub(crate) fn to_ui_rows(
    views: Vec<McpServerView>,
    health: &BTreeMap<String, McpServerHealth>,
) -> Vec<McpServerRowData> {
    views
        .into_iter()
        .map(|v| {
            let h = health.get(&v.id);
            let (status_label, status_line) = if v.enabled {
                match h {
                    Some(h) if h.state == McpHealthState::Disabled => (
                        "Enabled (not connected)".to_string(),
                        "Enabled in settings; session not connected".to_string(),
                    ),
                    Some(h) => (h.label().to_string(), h.status_line()),
                    None => ("Connecting".to_string(), "Enabled (not tested)".to_string()),
                }
            } else {
                match h {
                    Some(h) if h.tool_count > 0 => (
                        "Disabled".to_string(),
                        format!("Disabled (test OK: {} tools)", h.tool_count),
                    ),
                    _ => ("Disabled".to_string(), "Disabled".to_string()),
                }
            };
            McpServerRowData {
                id: v.id,
                name: v.name,
                transport: v.transport,
                command: v.command,
                args: v.args,
                env: v.env,
                url: v.url,
                headers: v.headers,
                enabled: v.enabled,
                auth_mode: v.auth_mode,
                client_id: v.oauth_config.client_id,
                scope: v.oauth_config.scope,
                callback_port: v.oauth_config.callback_port,
                has_client_secret: v.oauth_config.client_secret.is_some(),
                protocol: v.protocol,
                timeout_ms: v.timeout_ms,
                status_label,
                status_line,
            }
        })
        .collect()
}

pub(crate) fn merge_form_secret_map(
    existing: &BTreeMap<String, String>,
    parsed: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in parsed {
        if v.is_empty() || v == MCP_SECRET_MASK || v == MCP_UI_SECRET_MASK {
            if let Some(orig) = existing.get(k) {
                out.insert(k.clone(), orig.clone());
            }
            continue;
        }
        out.insert(k.clone(), v.clone());
    }
    out
}

pub(crate) fn merge_import_mask_map(
    existing: &BTreeMap<String, String>,
    imported: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in imported {
        if v == MCP_SECRET_MASK {
            match existing.get(k) {
                Some(orig) => {
                    out.insert(k.clone(), orig.clone());
                }
                None => {
                    out.insert(k.clone(), String::new());
                }
            }
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

pub(crate) fn form_to_server_draft(
    form: &McpFormDraft,
    existing: Option<&McpServerRecord>,
) -> Result<McpServerDraft, String> {
    form.validate()?;
    let parsed_env = parse_env_lines(&form.env_text)?;
    let parsed_headers = parse_header_lines(&form.headers_text)?;
    let empty_map = BTreeMap::new();
    let env = merge_form_secret_map(existing.map(|r| &r.env).unwrap_or(&empty_map), &parsed_env);
    let headers = merge_form_secret_map(
        existing.map(|r| &r.headers).unwrap_or(&empty_map),
        &parsed_headers,
    );
    let client_secret = {
        let input = form.client_secret.trim();
        if !input.is_empty() && input != MCP_UI_SECRET_MASK && input != MCP_SECRET_MASK {
            Some(form.client_secret.clone())
        } else {
            existing.and_then(|r| r.oauth_config.client_secret.clone())
        }
    };
    let args: Vec<String> = form
        .args_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    let callback_port = if form.callback_port.trim().is_empty() {
        None
    } else {
        form.callback_port.trim().parse::<u16>().ok()
    };
    let timeout_ms = if form.timeout_ms.trim().is_empty() {
        None
    } else {
        form.timeout_ms.trim().parse::<u64>().ok()
    };
    let opt_str = |s: &str| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    };
    let prev_oauth = existing.map(|r| &r.oauth_config);
    let oauth_config = OAuthClientConfig {
        client_id: opt_str(&form.client_id),
        client_secret,
        scope: opt_str(&form.scope),
        callback_port,
        redirect_uri: prev_oauth.and_then(|o| o.redirect_uri.clone()),
        client_metadata_url: prev_oauth.and_then(|o| o.client_metadata_url.clone()),
        auth_server_metadata_url: prev_oauth.and_then(|o| o.auth_server_metadata_url.clone()),
    };
    Ok(McpServerDraft {
        name: form.name.trim().to_string(),
        transport: form.transport,
        command: if form.transport == McpTransport::Stdio {
            Some(form.command.trim().to_string())
        } else {
            None
        },
        args: if form.transport == McpTransport::Stdio {
            args
        } else {
            Vec::new()
        },
        cwd: existing.and_then(|r| r.cwd.clone()),
        env: if form.transport == McpTransport::Stdio {
            env
        } else {
            BTreeMap::new()
        },
        url: if form.transport == McpTransport::Http {
            Some(form.url.trim().to_string())
        } else {
            None
        },
        headers,
        enabled: form.enabled,
        auth_mode: form.auth_mode,
        oauth_config,
        protocol: form.protocol.clone(),
        timeout_ms,
    })
}

pub(crate) async fn load_ui_rows(
    svc: &McpServersService,
    manager: &McpManager,
) -> Result<Vec<McpServerRowData>, String> {
    let views = svc.list().await.map_err(|e| e.to_string())?;
    Ok(to_ui_rows(views, &manager.list_health()))
}

pub(crate) async fn run_mcp_test(
    manager: &McpManager,
    svc: &McpServersService,
    target: &McpTestTarget,
) -> Result<McpTestReport, String> {
    let notice = match target {
        McpTestTarget::All => {
            let records = svc.list_records().await.map_err(|e| e.to_string())?;
            for rec in &records {
                if rec.enabled {
                    let _ = manager.healthcheck(&rec.id).await;
                }
            }
            let rows = load_ui_rows(svc, manager).await?;
            summarize_mcp_rows(&rows).replacen("MCP status", "MCP test finished", 1)
        }
        McpTestTarget::Id(id) => {
            let h = manager.healthcheck(id).await.map_err(|e| e.to_string())?;
            format!("MCP test: {}", h.status_line())
        }
        McpTestTarget::Name(name) => match manager.healthcheck_by_name(name).await {
            Ok(h) => format!("MCP test {name}: {}", h.status_line()),
            Err(e) => {
                let msg: String = e.to_string().chars().take(200).collect();
                format!("MCP test {name}: {msg}")
            }
        },
    };
    let rows = load_ui_rows(svc, manager).await?;
    Ok(McpTestReport { rows, notice })
}

pub(crate) async fn import_mcp_batch(
    svc: &McpServersService,
    manager: &McpManager,
    text: &str,
) -> Result<Vec<McpServerRowData>, String> {
    let parsed = tessari_chat_infrastructure::mcp::config::parse_mcp_json(text, None)
        .map_err(|e| e.to_string())?;
    let existing = svc.list_records().await.map_err(|e| e.to_string())?;
    let by_name: BTreeMap<String, McpServerRecord> =
        existing.into_iter().map(|r| (r.name.clone(), r)).collect();
    let mut drafts = Vec::with_capacity(parsed.servers.len());
    for mut draft in parsed.servers {
        if let Some(prev) = by_name.get(draft.name.trim()) {
            draft.env = merge_import_mask_map(&prev.env, &draft.env);
            draft.headers = merge_import_mask_map(&prev.headers, &draft.headers);
            if draft.oauth_config.client_secret.as_deref() == Some(MCP_SECRET_MASK) {
                draft.oauth_config.client_secret = prev.oauth_config.client_secret.clone();
            }
        }
        drafts.push(draft);
    }
    svc.upsert_import_batch(drafts)
        .await
        .map_err(|e| e.to_string())?;
    load_ui_rows(svc, manager).await
}

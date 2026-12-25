//! Bridge conversions between StorageStore/infra server types and UI Server DTOs.

use std::sync::Arc;

use tessari_chat_infrastructure::server::{
    ActivityStats, LoadedModel, ModelProvider, RequestFilter, RequestRecord, RequestStatus,
    ServerManager, ServerSettings, ServerStatusInfo,
};

use crate::store::ActiveEngine;
use tessari_chat_ui::{
    ActivityRowStatus, ActivityStatsData, RequestRowData, ServerSettingsData, ServerSnapshot,
    ServerSnippetsData, ServerStatusData,
};

pub(crate) fn provider_from_active(
    active: Arc<tokio::sync::RwLock<ActiveEngine>>,
) -> Arc<dyn ModelProvider> {
    Arc::new(move || {
        let active = Arc::clone(&active);
        async move {
            let guard = active.read().await;
            let engine = guard.engine.clone()?;
            let context_window = engine.context_window();
            Some(LoadedModel {
                engine,
                engine_id: guard.id.clone(),
                label: guard.label.clone(),
                context_window,
            })
        }
    })
}

pub(crate) fn to_infra_settings(d: ServerSettingsData) -> ServerSettings {
    ServerSettings {
        host: d.host,
        port: d.port,
        api_prefix: d.api_prefix,
        api_key: d.api_key,
        share_lan: d.share_lan,
        auto_start: d.auto_start,
        cors_origin: d.cors_origin,
        trusted_hosts: d.trusted_hosts,
        max_in_flight: d.max_in_flight,
        rate_limit_per_min: d.rate_limit_per_min,
        max_body_bytes: d.max_body_bytes,
        request_timeout_secs: d.request_timeout_secs,
    }
}

pub(crate) fn to_ui_settings(s: &ServerSettings) -> ServerSettingsData {
    ServerSettingsData {
        host: s.host.clone(),
        port: s.port,
        api_prefix: s.api_prefix.clone(),
        api_key: s.api_key.clone(),
        share_lan: s.share_lan,
        auto_start: s.auto_start,
        cors_origin: s.cors_origin.clone(),
        trusted_hosts: s.trusted_hosts.clone(),
        max_in_flight: s.max_in_flight,
        rate_limit_per_min: s.rate_limit_per_min,
        max_body_bytes: s.max_body_bytes,
        request_timeout_secs: s.request_timeout_secs,
    }
}

pub(crate) fn to_ui_status(s: ServerStatusInfo) -> ServerStatusData {
    ServerStatusData {
        running: s.running,
        port: s.port,
        bind_host: s.bind_host,
        base_url: s.base_url,
        bare_url: s.bare_url,
        model_id: s.model_id,
        api_listening: s.api_listening,
        model_ready: s.model_ready,
    }
}

fn to_ui_stats(s: ActivityStats) -> ActivityStatsData {
    ActivityStatsData {
        in_flight: s.in_flight,
        requests: s.requests,
        completed: s.completed,
        errors: s.errors,
        avg_latency_ms: s.avg_latency_ms,
        throughput_tps: s.throughput_tps,
    }
}

fn to_ui_rows(rows: Vec<RequestRecord>) -> Vec<RequestRowData> {
    rows.into_iter()
        .map(|r| {
            let status = match r.status {
                RequestStatus::Active => ActivityRowStatus::Active,
                RequestStatus::Done => ActivityRowStatus::Done,
                RequestStatus::Error => ActivityRowStatus::Error,
            };
            RequestRowData {
                seq: r.seq,
                endpoint: r.endpoint,
                client: r.client,
                model: r.model,
                status,
                started_millis: r.started_millis,
                latency_ms: r.latency_ms,
                ttft_ms: r.ttft_ms,
                prompt_tokens: r.prompt_tokens,
                completion_tokens: r.completion_tokens,
                prompt_preview: r.prompt_preview,
                reply_preview: r.reply_preview,
                error: r.error,
            }
        })
        .collect()
}

pub(crate) async fn load_settings(
    settings: &tessari_chat_storage::settings::SettingsService,
) -> ServerSettings {
    match settings.get::<ServerSettings>("server_settings").await {
        Ok(Some(cfg)) => cfg,
        Ok(None) => ServerSettings::default(),
        Err(err) => {
            tracing::warn!(error = %err, "server_settings decode failed; using defaults");
            ServerSettings::default()
        }
    }
}

pub(crate) async fn build_snapshot(
    mgr: &ServerManager,
    saved: &ServerSettings,
    context_window: Option<u64>,
) -> ServerSnapshot {
    let st = mgr.status().await;
    let port = if st.running { st.port } else { saved.port };
    let bare = saved.bare_url_for_port(port);
    let prefix = saved.normalized_prefix();
    let model = st
        .model_id
        .clone()
        .unwrap_or_else(|| "<model-id>".to_string());
    let key = if saved.api_key.is_empty() {
        None
    } else {
        Some(saved.api_key.as_str())
    };
    let snippets = ServerSnippetsData {
        chat_completions: tessari_chat_infrastructure::server::curl_chat_completions(
            &bare, &prefix, &model, key,
        ),
        responses: tessari_chat_infrastructure::server::curl_responses(&bare, &prefix, &model, key),
        anthropic: tessari_chat_infrastructure::server::curl_anthropic(&bare, &prefix, &model, key),
    };
    let (stats, rows) = mgr.telemetry().snapshot(RequestFilter::All, "");
    let base_url = if st.running {
        st.base_url.clone()
    } else {
        saved.base_url_for_port(port)
    };
    ServerSnapshot {
        status: ServerStatusData {
            base_url,
            ..to_ui_status(st)
        },
        settings: to_ui_settings(saved),
        stats: to_ui_stats(stats),
        rows: to_ui_rows(rows),
        snippets,
        context_window,
    }
}

fn to_ui_tools(
    list: Vec<tessari_chat_infrastructure::server::IntegrationInfo>,
) -> Vec<tessari_chat_ui::IntegrationToolDto> {
    list.into_iter()
        .map(|i| tessari_chat_ui::IntegrationToolDto {
            id: i.id,
            name: i.name,
            tagline: i.tagline,
            kind: i.kind,
            docs_url: i.docs_url,
            configurable: i.configurable,
            requires_model: i.requires_model,
            min_context: i.min_context,
            endpoint_with_prefix: i.endpoint_with_prefix,
            detected: i.detected,
            connected: i.connected,
            steps: i.steps,
            guide_snippet: i.guide_snippet,
        })
        .collect()
}

pub(crate) fn runtime_client_dirs() -> (std::path::PathBuf, std::path::PathBuf) {
    use std::path::PathBuf;
    use tessari_chat_infrastructure::server::{claude_config_dir, codex_home};
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let claude = claude_config_dir(&home, std::env::var("CLAUDE_CONFIG_DIR").ok().as_deref());
    let codex = codex_home(&home, std::env::var("CODEX_HOME").ok().as_deref());
    (claude, codex)
}

pub(crate) async fn integrations_with_dirs(
    mgr: &ServerManager,
    settings_service: &tessari_chat_storage::settings::SettingsService,
    claude_dir: std::path::PathBuf,
    codex_dir: std::path::PathBuf,
) -> Result<Vec<tessari_chat_ui::IntegrationToolDto>, String> {
    use tessari_chat_infrastructure::server::{
        build_catalog, claude_is_connected, codex_is_connected, detect_bin_on_system,
    };
    let cfg = load_settings(settings_service).await;
    let st = mgr.status().await;
    let port = if st.running { st.port } else { cfg.port };
    let bare = cfg.bare_url_for_port(port);
    let base = cfg.base_url_for_port(port);
    let prefix = cfg.normalized_prefix();
    let model = st.model_id;
    let key = if cfg.api_key.is_empty() {
        None
    } else {
        Some(cfg.api_key)
    };
    tokio::task::spawn_blocking(move || {
        let cc = claude_is_connected(&claude_dir);
        let xc = codex_is_connected(&codex_dir);
        build_catalog(&tessari_chat_infrastructure::server::CatalogContext {
            bare_url: &bare,
            base_url: &base,
            prefix: &prefix,
            model: model.as_deref(),
            api_key: key.as_deref(),
            claude_connected: cc,
            codex_connected: xc,
            detect: &|bin| detect_bin_on_system(bin).is_some(),
        })
    })
    .await
    .map(to_ui_tools)
    .map_err(|e| format!("integration catalog worker failed: {e}"))
}

async fn run_fs<T, F>(work: F) -> tessari_chat_infrastructure::server::ServerResult<T>
where
    F: FnOnce() -> tessari_chat_infrastructure::server::ServerResult<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work).await.map_err(|e| {
        tessari_chat_infrastructure::server::ServerError::Integration(format!(
            "config worker failed: {e}"
        ))
    })?
}

pub(crate) async fn connect_tool_with_dirs(
    mgr: &ServerManager,
    settings_service: &tessari_chat_storage::settings::SettingsService,
    active: &Arc<tokio::sync::RwLock<ActiveEngine>>,
    claude_dir: std::path::PathBuf,
    codex_dir: std::path::PathBuf,
    tool_id: &str,
    allow_foreign_override: bool,
) -> Result<tessari_chat_ui::ToolConnectOutcome, String> {
    use tessari_chat_infrastructure::server::{
        claude_connect, codex_connect, is_configurable_tool, min_context_for, ServerError,
    };
    if !is_configurable_tool(tool_id) {
        return Err(format!(
            "tool '{tool_id}' has no one-click config writer; use its Guide card"
        ));
    }
    let cfg = load_settings(settings_service).await;
    // Start listener first so bound port is real (even when configured port is 0).
    let started = mgr.start(cfg.clone()).await.map_err(|e| e.to_string())?;
    let real_port = started.port;
    let bare_url = cfg.bare_url_for_port(real_port);
    let base_url = cfg.base_url_for_port(real_port);
    let model_label = started.model_id;
    let context_window = {
        let slot = active.read().await;
        slot.engine.as_ref().and_then(|e| e.context_window())
    };
    let min_ctx = min_context_for(tool_id).unwrap_or(32768);
    if let Some(cw) = context_window {
        if cw < min_ctx {
            return Err(format!(
                "model context window {cw} tokens is below the {min_ctx} token minimum for {tool_id}"
            ));
        }
    }

    match tool_id {
        "claude-code" => {
            let cd = claude_dir.clone();
            let bu = bare_url.clone();
            let ml = model_label.clone();
            let key = if cfg.api_key.is_empty() {
                None
            } else {
                Some(cfg.api_key.clone())
            };
            let res = run_fs(move || {
                claude_connect(
                    &cd,
                    &bu,
                    ml.as_deref(),
                    key.as_deref(),
                    context_window,
                    allow_foreign_override,
                )
            })
            .await;
            match res {
                Ok(()) => {
                    let snapshot = build_snapshot(mgr, &cfg, context_window).await;
                    Ok(tessari_chat_ui::ToolConnectOutcome {
                        connected: true,
                        conflict: None,
                        message: "Claude Code configured. Restart open Claude Code sessions to apply settings.json.".to_string(),
                        snapshot: Some(Box::new(snapshot)),
                    })
                }
                Err(e @ ServerError::Conflict(_)) => Ok(tessari_chat_ui::ToolConnectOutcome {
                    connected: false,
                    message: e.to_string(),
                    conflict: Some(e.to_string()),
                    snapshot: None,
                }),
                Err(e) => Err(e.to_string()),
            }
        }
        "codex" => {
            let Some(model) = model_label.clone().filter(|m| !m.is_empty()) else {
                return Err("validation error: Codex requires a loaded active model".to_string());
            };
            let cd = codex_dir.clone();
            let bu = base_url.clone();
            let key = if cfg.api_key.is_empty() {
                None
            } else {
                Some(cfg.api_key.clone())
            };
            let res =
                run_fs(move || codex_connect(&cd, &model, &bu, key.as_deref(), context_window))
                    .await;
            match res {
                Ok(()) => {
                    let note = if cfg.api_key.is_empty() {
                        "Codex profile written. Run: codex --profile tessari-chat (Codex 0.134.0+)"
                            .to_string()
                    } else {
                        "Codex profile written. Export TESSARI_CHAT_API_KEY with your server key, then run: codex --profile tessari-chat".to_string()
                    };
                    let snapshot = build_snapshot(mgr, &cfg, context_window).await;
                    Ok(tessari_chat_ui::ToolConnectOutcome {
                        connected: true,
                        conflict: None,
                        message: note,
                        snapshot: Some(Box::new(snapshot)),
                    })
                }
                Err(e @ ServerError::Conflict(_)) => Ok(tessari_chat_ui::ToolConnectOutcome {
                    connected: false,
                    message: e.to_string(),
                    conflict: Some(e.to_string()),
                    snapshot: None,
                }),
                Err(e) => Err(e.to_string()),
            }
        }
        other => Err(format!("unknown one-click tool '{other}'")),
    }
}

pub(crate) async fn disconnect_tool_with_dirs(
    claude_dir: std::path::PathBuf,
    codex_dir: std::path::PathBuf,
    tool_id: &str,
) -> Result<(), String> {
    use tessari_chat_infrastructure::server::{claude_disconnect, codex_disconnect};
    match tool_id {
        "claude-code" => run_fs(move || claude_disconnect(&claude_dir).map(|_| ()))
            .await
            .map_err(|e| e.to_string()),
        "codex" => run_fs(move || codex_disconnect(&codex_dir).map(|_| ()))
            .await
            .map_err(|e| e.to_string()),
        other => Err(format!(
            "tool '{other}' has no one-click connector to disconnect"
        )),
    }
}

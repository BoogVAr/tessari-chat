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

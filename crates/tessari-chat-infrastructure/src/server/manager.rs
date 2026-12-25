//! Lifecycle manager for the in-process model server.

use std::sync::Arc;

use tokio::sync::Mutex;

use super::config::ServerSettings;
use super::error::ServerResult;
use super::http::{start_http_server, RunningServer};
use super::model_provider::ModelProvider;
use super::telemetry::RequestTelemetry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatusInfo {
    pub running: bool,
    pub port: u16,
    pub bind_host: String,
    pub base_url: String,
    pub bare_url: String,
    pub model_id: Option<String>,
    pub api_listening: bool,
    pub model_ready: bool,
}

struct ManagerInner {
    settings: ServerSettings,
    server: Option<RunningServer>,
}

pub struct ServerManager {
    provider: Arc<dyn ModelProvider>,
    telemetry: Arc<RequestTelemetry>,
    // Tokio Mutex: serializes concurrent Start/Stop/Status commands across await points.
    inner: Mutex<ManagerInner>,
}

impl ServerManager {
    pub fn new(provider: Arc<dyn ModelProvider>) -> Self {
        Self {
            provider,
            telemetry: Arc::new(RequestTelemetry::new()),
            inner: Mutex::new(ManagerInner {
                settings: ServerSettings::default(),
                server: None,
            }),
        }
    }

    pub fn telemetry(&self) -> Arc<RequestTelemetry> {
        Arc::clone(&self.telemetry)
    }

    pub async fn start(&self, settings: ServerSettings) -> ServerResult<ServerStatusInfo> {
        settings.validate()?;
        let mut inner = self.inner.lock().await;
        if inner.server.is_some() {
            if inner.settings == settings {
                let status = self.build_status(inner.server.as_ref(), &settings).await;
                return Ok(status);
            }
            if let Some(old) = inner.server.take() {
                old.stop().await?;
            }
        }
        let srv = start_http_server(
            settings.clone(),
            Arc::clone(&self.provider),
            Arc::clone(&self.telemetry),
        )
        .await?;
        let status = self.build_status(Some(&srv), &settings).await;
        inner.settings = settings;
        inner.server = Some(srv);
        Ok(status)
    }

    pub async fn stop(&self) -> ServerResult<()> {
        let mut inner = self.inner.lock().await;
        if let Some(srv) = inner.server.take() {
            srv.stop().await?;
        }
        Ok(())
    }

    pub async fn status(&self) -> ServerStatusInfo {
        let inner = self.inner.lock().await;
        let settings = inner
            .server
            .as_ref()
            .map(|s| s.settings().clone())
            .unwrap_or_else(|| inner.settings.clone());
        self.build_status(inner.server.as_ref(), &settings).await
    }

    async fn build_status(
        &self,
        srv: Option<&RunningServer>,
        settings: &ServerSettings,
    ) -> ServerStatusInfo {
        let port = srv.map(|s| s.port()).unwrap_or(settings.port);
        let model = self.provider.current_model().await;
        let model_id = model.as_ref().map(|m| m.label.clone());
        let model_ready = model_id.is_some();
        ServerStatusInfo {
            running: srv.is_some(),
            port,
            bind_host: settings.effective_bind_host(),
            base_url: settings.base_url_for_port(port),
            bare_url: settings.bare_url_for_port(port),
            model_id,
            api_listening: srv.is_some(),
            model_ready,
        }
    }
}

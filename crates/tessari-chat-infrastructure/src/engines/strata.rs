//! Strata sidecar engine: launches a `.strata` pack (or a compatible GGUF)
//! through the Strata control CLI and talks to its OpenAI-compatible server.
//!
//! A server that is already answering on the configured port is ATTACHED to —
//! never restarted and never stopped: the user's own running Strata engine is
//! left untouched. Only a launch this engine started is stopped on shutdown.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

use super::OpenAiCompatibleEngine;

/// How long we wait for the Strata server to answer (downloads and engine
/// tuning can take a long while on first launch).
const START_TIMEOUT: Duration = Duration::from_secs(300);
/// How long `strata launch --stop` gets to bring the server down.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

/// An engine backed by a Strata-managed model server.
pub struct StrataEngine {
    binary: PathBuf,
    model_path: String,
    port: u16,
    context_tokens: u64,
    attached: Arc<AtomicBool>,
    inner: OpenAiCompatibleEngine,
}

/// Resolves the Strata control CLI: `TESSARI_CHAT_STRATA` first, then the
/// desktop app's bundled CLI, then `strata` on `PATH`.
pub fn resolve_strata() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("TESSARI_CHAT_STRATA") {
        let path = PathBuf::from(custom);
        if path.is_file() {
            return Some(path);
        }
    }
    let bundled = PathBuf::from("/Applications/Strata.app/Contents/Resources/control/bin/strata");
    if bundled.is_file() {
        return Some(bundled);
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("strata");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

impl StrataEngine {
    /// Composes the engine around the Strata CLI, a model pack path and a
    /// loopback port. `context_tokens` is handed to `strata launch --context`.
    pub fn new(
        id: tessari_chat_types::EngineId,
        binary: impl Into<PathBuf>,
        model_path: impl Into<String>,
        port: u16,
        context_tokens: u64,
    ) -> tessari_chat_core::Result<Self> {
        let model_path = model_path.into();
        if model_path.trim().is_empty() {
            return Err(tessari_chat_core::Error::Validation(
                "strata model path is empty",
            ));
        }
        let label = PathBuf::from(&model_path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "strata-model".to_string());
        let inner = OpenAiCompatibleEngine::new(id, format!("http://127.0.0.1:{port}/v1"), label)?;
        Ok(Self {
            binary: binary.into(),
            model_path,
            port,
            context_tokens: context_tokens.max(1),
            attached: Arc::new(AtomicBool::new(false)),
            inner,
        })
    }

    /// Starts the server (or attaches to one already answering on the port).
    pub async fn start(&self) -> tessari_chat_core::Result<()> {
        if self.probe().await {
            self.attached.store(true, Ordering::Release);
            return Ok(());
        }
        let mut child = Command::new(&self.binary)
            .arg("launch")
            .arg("--model-path")
            .arg(&self.model_path)
            .arg("--context")
            .arg(self.context_tokens.to_string())
            .arg("--port")
            .arg(self.port.to_string())
            // Local-only launch managed by us: no key on loopback, same
            // default-trust level as the other local sidecars.
            .arg("--no-api-key")
            .arg("--yes")
            .arg("--no-tui")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| tessari_chat_core::Error::Engine(error.to_string()))?;

        match timeout(START_TIMEOUT, self.wait_ready()).await {
            // `--no-tui` returns after startup while the server keeps running
            // in the background; reap the launcher if it is still around.
            Ok(Ok(())) => {
                let _ = child.kill().await;
                Ok(())
            }
            Ok(Err(error)) => {
                let _ = child.kill().await;
                Err(error)
            }
            Err(_) => {
                let _ = child.kill().await;
                Err(tessari_chat_core::Error::Engine(
                    "strata server did not become ready in time".to_string(),
                ))
            }
        }
    }

    /// Stops the server when (and only when) this engine started it.
    pub async fn stop(&self) {
        if self.attached.load(Ordering::Acquire) {
            return;
        }
        let _ = timeout(
            STOP_TIMEOUT,
            Command::new(&self.binary)
                .arg("launch")
                .arg("--stop")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status(),
        )
        .await;
    }

    async fn probe(&self) -> bool {
        self.get("/health").await || self.get("/v1/models").await
    }

    async fn wait_ready(&self) -> tessari_chat_core::Result<()> {
        loop {
            if self.get("/health").await {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    async fn get(&self, path: &str) -> bool {
        let url = format!("http://127.0.0.1:{}{}", self.port, path);
        matches!(
            reqwest::Client::new().get(&url).send().await,
            Ok(response) if response.status().is_success()
        )
    }
}

impl tessari_chat_core::engines::Engine for StrataEngine {
    fn stream_chat(
        &self,
        request: tessari_chat_core::engines::ChatRequest,
    ) -> futures::stream::BoxStream<
        '_,
        tessari_chat_core::Result<tessari_chat_core::engines::EngineEvent>,
    > {
        self.inner.stream_chat(request)
    }

    fn shutdown(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(async move {
            self.stop().await;
        })
    }

    fn context_window(&self) -> Option<u64> {
        Some(self.context_tokens)
    }
}

#[cfg(test)]
mod tests {
    use tessari_chat_core::engines::Engine;

    use super::*;

    #[test]
    fn rejects_empty_model_path() {
        let result = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            " ",
            47931,
            8192,
        );
        assert!(matches!(
            result,
            Err(tessari_chat_core::Error::Validation(_))
        ));
    }

    #[test]
    fn context_window_comes_from_launch_flag() {
        let engine = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "/models/pack.strata",
            47931,
            32768,
        )
        .unwrap();
        assert_eq!(engine.context_window(), Some(32768));
        assert!(!engine.attached.load(Ordering::Acquire));
    }
}

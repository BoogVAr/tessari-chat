//! MLX sidecar engine: manages a `mlx_lm.server` (Python) process and talks
//! to it over its OpenAI-compatible endpoint. macOS Apple Silicon only.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::time::timeout;

use super::OpenAiCompatibleEngine;
use tessari_chat_core::engines::DrafterSpec as DraftSpec;

/// How long we wait for the server to answer.
const START_TIMEOUT: Duration = Duration::from_secs(120);

/// An engine backed by a managed `mlx_lm.server` child process.
///
/// Requires `pip install mlx-lm` in the Python environment the app was
/// started with; `python` is resolved from `PATH`.
pub struct MlxEngine {
    process: Arc<Mutex<Option<Child>>>,
    python: PathBuf,
    model_repo: String,
    port: u16,
    draft: Option<DraftSpec>,
    inner: OpenAiCompatibleEngine,
}

/// Resolves a Python interpreter: `TESSARI_CHAT_PYTHON` first, then `python3`
/// / `python` on `PATH`.
pub fn resolve_python() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("TESSARI_CHAT_PYTHON") {
        let path = PathBuf::from(custom);
        if path.is_file() {
            return Some(path);
        }
    }
    // GUI launches inherit a minimal PATH (LaunchServices), hiding pyenv
    // and homebrew installs — search the standard locations too.
    super::paths::system_binary(&["python3", "python"])
}

impl MlxEngine {
    /// Composes the engine around a Python interpreter and an MLX model —
    /// a Hugging Face repo (e.g. `mlx-community/Qwen2.5-7B-Instruct-4bit`)
    /// or a local directory with MLX weights — plus a loopback port.
    pub fn new(
        id: tessari_chat_types::EngineId,
        python: impl Into<PathBuf>,
        model_repo: impl Into<String>,
        port: u16,
    ) -> tessari_chat_core::Result<Self> {
        let model_repo = model_repo.into();
        if model_repo.trim().is_empty() {
            return Err(tessari_chat_core::Error::Validation(
                "mlx model repo is empty",
            ));
        }
        let inner = OpenAiCompatibleEngine::new(
            id,
            format!("http://127.0.0.1:{port}/v1"),
            model_repo.clone(),
        )?;
        Ok(Self {
            process: Arc::new(Mutex::new(None)),
            python: python.into(),
            model_repo,
            port,
            draft: None,
            inner,
        })
    }

    /// Attaches a speculative-decoding draft model (mlx_lm ≥ 0.21 serves
    /// `--draft-model` + `--num-draft-tokens`; the draft must share the
    /// target's tokenizer).
    pub fn with_draft(mut self, draft: DraftSpec) -> Self {
        self.draft = Some(draft);
        self
    }

    /// Python interpreter path this engine manages.
    pub fn python(&self) -> &PathBuf {
        &self.python
    }

    /// Starts the sidecar and waits for its endpoint.
    pub async fn start(&self) -> tessari_chat_core::Result<()> {
        super::sidecar::reclaim_loopback_port(self.port)
            .await
            .map_err(tessari_chat_core::Error::Engine)?;
        let mut command = Command::new(&self.python);
        command
            .arg("-m")
            .arg("mlx_lm.server")
            .arg("--model")
            .arg(&self.model_repo)
            .arg("--port")
            .arg(self.port.to_string());
        if let Some(draft) = &self.draft {
            command.arg("--draft-model").arg(&draft.model);
            command
                .arg("--num-draft-tokens")
                .arg(draft.draft_tokens.to_string());
        }
        let mut process = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| tessari_chat_core::Error::Engine(error.to_string()))?;

        let ready = timeout(START_TIMEOUT, self.wait_ready()).await;
        match ready {
            Ok(Ok(())) => {
                *self.process.lock().await = Some(process);
                Ok(())
            }
            Ok(Err(error)) => {
                let _ = process.kill().await;
                Err(error)
            }
            Err(_) => {
                let _ = process.kill().await;
                Err(tessari_chat_core::Error::Engine(
                    "mlx_lm.server did not become ready in time".to_string(),
                ))
            }
        }
    }

    /// Stops the managed sidecar process.
    pub async fn stop(&self) {
        if let Some(mut process) = self.process.lock().await.take() {
            let _ = process.kill().await;
        }
    }

    async fn wait_ready(&self) -> tessari_chat_core::Result<()> {
        let url = format!("http://127.0.0.1:{}/v1/models", self.port);
        loop {
            match reqwest::Client::new().get(&url).send().await {
                Ok(response) if response.status().is_success() => return Ok(()),
                _ => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        }
    }
}

impl tessari_chat_core::engines::Engine for MlxEngine {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_model_repo() {
        let result = MlxEngine::new(
            tessari_chat_types::EngineId::new("mlx"),
            "/usr/bin/python3",
            " ",
            8080,
        );
        assert!(matches!(
            result,
            Err(tessari_chat_core::Error::Validation(_))
        ));
    }
}

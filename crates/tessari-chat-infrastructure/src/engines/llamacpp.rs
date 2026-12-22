//! llama.cpp sidecar engine: manages a `llama-server` process and talks to it
//! over its OpenAI-compatible endpoint.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::time::timeout;

use super::OpenAiCompatibleEngine;

/// How long we wait for the server to answer its port.
const START_TIMEOUT: Duration = Duration::from_secs(60);

/// An engine backed by a managed `llama-server` child process.
pub struct LlamaCppEngine {
    process: Arc<Mutex<Option<Child>>>,
    server_binary: PathBuf,
    model_path: PathBuf,
    port: u16,
    inner: OpenAiCompatibleEngine,
}

impl LlamaCppEngine {
    /// Composes the engine around a server binary, a GGUF model and a loopback port.
    pub fn new(
        id: tessari_chat_types::EngineId,
        server_binary: impl Into<PathBuf>,
        model_path: impl Into<PathBuf>,
        port: u16,
    ) -> tessari_chat_core::Result<Self> {
        let model_path = model_path.into();
        if !model_path.as_path().exists() {
            return Err(tessari_chat_core::Error::Validation(
                "llama.cpp model file does not exist",
            ));
        }
        let model_name = model_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("model")
            .to_string();
        let inner =
            OpenAiCompatibleEngine::new(id, format!("http://127.0.0.1:{port}/v1"), model_name)?;
        Ok(Self {
            process: Arc::new(Mutex::new(None)),
            server_binary: server_binary.into(),
            model_path,
            port,
            inner,
        })
    }

    /// Server binary path this engine manages.
    pub fn server_binary(&self) -> &Path {
        &self.server_binary
    }

    /// Starts the server process and waits for its endpoint to accept connections.
    pub async fn start(&self) -> tessari_chat_core::Result<()> {
        let mut process = Command::new(&self.server_binary)
            .arg("--model")
            .arg(&self.model_path)
            .arg("--port")
            .arg(self.port.to_string())
            .arg("--host")
            .arg("127.0.0.1")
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
                    "llama-server did not become ready in time".to_string(),
                ))
            }
        }
    }

    /// Stops the managed server process.
    pub async fn stop(&self) {
        if let Some(mut process) = self.process.lock().await.take() {
            let _ = process.kill().await;
        }
    }

    async fn wait_ready(&self) -> tessari_chat_core::Result<()> {
        let url = format!("http://127.0.0.1:{}/health", self.port);
        loop {
            match reqwest::Client::new().get(&url).send().await {
                Ok(response) if response.status().is_success() => return Ok(()),
                _ => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
    }
}

impl tessari_chat_core::engines::Engine for LlamaCppEngine {
    fn stream_chat(
        &self,
        request: tessari_chat_core::engines::ChatRequest,
    ) -> futures::stream::BoxStream<
        '_,
        tessari_chat_core::Result<tessari_chat_core::engines::EngineEvent>,
    > {
        self.inner.stream_chat(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_model_file() {
        let result = LlamaCppEngine::new(
            tessari_chat_types::EngineId::new("llamacpp"),
            "/nonexistent/llama-server",
            "/nonexistent/model.gguf",
            8080,
        );
        assert!(matches!(
            result,
            Err(tessari_chat_core::Error::Validation(_))
        ));
    }
}

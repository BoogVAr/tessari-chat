//! Strata sidecar engine: launches a `.strata` pack (or a compatible GGUF)
//! through the Strata control CLI and talks to its OpenAI-compatible server.
//!
//! A server that is already answering on the configured port is ATTACHED to —
//! never restarted and never stopped: the user's own running Strata engine is
//! left untouched. Only a launch this engine started is stopped on shutdown.

use std::collections::BTreeMap;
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

/// Launch-tuning flags handed to `strata launch` (W-X4 accelerators).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StrataOptions {
    /// Conversation memory format for `--kv` (Strata names: int8, q4_0, k8v4,
    /// fp16).
    pub kv: Option<String>,
    /// Which drafter `--drafting` selects when drafting is on.
    pub drafting: StrataDrafting,
    /// Draft tokens per verify window for `--draft-tokens` (MTP 1..=7,
    /// DFlash2 accepts the same small window); None disables drafting.
    pub draft_tokens: Option<u8>,
    /// Explicitly disable draft layer (`mtp: false`, `drafting: off`, Qwen4 mode off).
    pub disable_drafting: bool,
    /// `--expert-cache N` override (None keeps base config value).
    pub expert_cache: Option<u32>,
    /// `--kv-resident N` override (`0` or `>= 20480` per native help).
    pub kv_resident: Option<u32>,
    /// `--prompt-cache N` override.
    pub prompt_cache: Option<u32>,
    /// `--conversation-cache-mib N` override.
    pub conversation_cache_mib: Option<u32>,
    /// Whitelisted `[A-Z0-9_]+` native environment overrides merged over config `env`.
    pub env: BTreeMap<String, String>,
}

/// Strata drafter kinds (`strata launch --help`, verified 0.2.40).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StrataDrafting {
    /// The model's MTP sidecar guesses several tokens per step.
    #[default]
    Mtp,
    /// DFlash2 block-diffusion drafter (downloaded once per model).
    Dflash2,
}

/// Supported `--kv` values on the bundled Metal native engine (plus `auto` used by run configs).
pub(crate) fn is_supported_kv_format(value: &str) -> bool {
    matches!(value, "fp16" | "int8" | "q4_0" | "k8v4" | "auto")
}

impl StrataOptions {
    /// Validates the option values (constructor contract).
    fn validate(&self) -> tessari_chat_core::Result<()> {
        if self
            .kv
            .as_deref()
            .is_some_and(|kv| !is_supported_kv_format(kv))
        {
            return Err(tessari_chat_core::Error::Validation(
                "strata kv must be one of fp16, int8, q4_0, k8v4, auto",
            ));
        }
        if let Some(tokens) = self.draft_tokens {
            if !(1..=7).contains(&tokens) {
                return Err(tessari_chat_core::Error::Validation(
                    "strata draft tokens outside 1..=7",
                ));
            }
        }
        if let Some(n) = self.kv_resident {
            if n != 0 && n < 20480 {
                return Err(tessari_chat_core::Error::Validation(
                    "strata kv_resident must be 0 or >= 20480",
                ));
            }
        }
        if self
            .env
            .keys()
            .any(|k| !super::strata_config::valid_env_key(k))
        {
            return Err(tessari_chat_core::Error::Validation(
                "strata env key must be non-empty [A-Z0-9_]+",
            ));
        }
        Ok(())
    }
}

/// An engine backed by a Strata-managed model server.
pub struct StrataEngine {
    binary: PathBuf,
    model_path: String,
    port: u16,
    context_tokens: u64,
    options: StrataOptions,
    attached: Arc<AtomicBool>,
    inner: OpenAiCompatibleEngine,
    /// Installed-model launch: the feed size token (`strata launch
    /// --model X`) instead of a raw model path.
    model_size: Option<String>,
    /// The Strata app's own launch path for an installed model: its install
    /// run-config served by `serve/server.py --config ...`. Never consults
    /// the feed, so a feed rename cannot redirect the launch at a different
    /// model or start a multi-GB download.
    install_config: Option<PathBuf>,
    /// The resident server child (install-config launches only, where the
    /// spawned process IS the server): killed on stop, unlike the
    /// `--no-tui` launcher which exits by itself and leaves the server.
    // bgv-allow(tokio-mutex): the guard spans `.await` (child.kill().await).
    child: Arc<tokio::sync::Mutex<Option<tokio::process::Child>>>,
    /// Directory holding derived run-config copies and server logs (never user install dir).
    runtime_dir: Option<PathBuf>,
    /// Log file of the last spawned `server.py` process (read on startup failure).
    last_log_path: std::sync::Mutex<Option<PathBuf>>,
}

pub use super::strata_process::resolve_strata;

impl StrataEngine {
    /// Composes the engine around the Strata CLI, a model pack path and a
    /// loopback port. `context_tokens` is handed to `strata launch --context`.
    pub fn new(
        id: tessari_chat_types::EngineId,
        binary: impl Into<PathBuf>,
        model_path: impl Into<String>,
        port: u16,
        context_tokens: u64,
        options: StrataOptions,
    ) -> tessari_chat_core::Result<Self> {
        let model_path = model_path.into();
        if model_path.trim().is_empty() {
            return Err(tessari_chat_core::Error::Validation(
                "strata model path is empty",
            ));
        }
        options.validate()?;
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
            options,
            attached: Arc::new(AtomicBool::new(false)),
            inner,
            model_size: None,
            install_config: None,
            child: Arc::new(tokio::sync::Mutex::new(None)),
            runtime_dir: None,
            last_log_path: std::sync::Mutex::new(None),
        })
    }

    /// Launches an INSTALLED Strata model by its feed size token.
    pub fn with_model_size(mut self, size: impl Into<String>) -> Self {
        self.model_size = Some(size.into());
        self
    }

    /// Launches an INSTALLED Strata model through its install run-config —
    /// the same path the Strata app itself uses. No feed lookup, no download.
    pub fn with_install_config(mut self, config: impl Into<PathBuf>) -> Self {
        self.install_config = Some(config.into());
        self
    }

    /// Sets directory for derived run-config copies and logs (outside user Strata install dir).
    pub fn with_runtime_dir(mut self, dir: PathBuf) -> Self {
        self.runtime_dir = Some(dir);
        self
    }

    /// True when `start` attached to an already running server on the port instead of spawning one.
    pub fn is_attached(&self) -> bool {
        self.attached.load(Ordering::Acquire)
    }

    pub(super) fn runtime_dir(&self) -> PathBuf {
        self.runtime_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("tessari-strata-runtime"))
    }

    pub(super) fn attach_would_discard_overrides(&self, base_context: Option<u64>) -> bool {
        if self.install_config.is_some() {
            super::strata_config::has_non_default_overrides(
                &self.options,
                self.context_tokens,
                base_context,
            )
        } else {
            self.options != StrataOptions::default()
        }
    }

    pub(super) fn runtime_paths(&self) -> (PathBuf, PathBuf) {
        let dir = self.runtime_dir();
        (
            dir.join(format!("run-{}.json", self.port)),
            dir.join(format!("run-{}.log", self.port)),
        )
    }

    /// The `strata launch` argument vector (extracted for testing).
    fn launch_args(&self) -> Vec<String> {
        super::strata_process::cli_launch_args(
            self.model_size.as_deref(),
            &self.model_path,
            self.context_tokens,
            self.port,
            &self.options,
        )
    }

    /// Starts the server (or attaches to one already answering on the port).
    pub async fn start(&self) -> tessari_chat_core::Result<()> {
        if self.probe().await {
            let base_ctx = match &self.install_config {
                Some(config) => {
                    let path = config.clone();
                    tokio::task::spawn_blocking(move || {
                        std::fs::read_to_string(path)
                            .ok()
                            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                            .and_then(|v| super::strata_config::base_context_tokens(&v))
                    })
                    .await
                    .unwrap_or(None)
                }
                None => None,
            };
            let has_overrides = self.attach_would_discard_overrides(base_ctx);
            if has_overrides {
                return Err(tessari_chat_core::Error::Engine(format!(
                    "strata port {} is already serving a model; explicit Strata overrides would NOT be applied to an attached server. Stop the server on that port or choose a free port.",
                    self.port
                )));
            }
            self.attached.store(true, Ordering::Release);
            return Ok(());
        }
        if let Some(config) = &self.install_config {
            return self.start_from_config(config).await;
        }
        let mut child = Command::new(&self.binary)
            .args(self.launch_args())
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
        // Install-config launches: the spawned python server.py IS the
        // resident server — kill it directly (`strata launch --stop` only
        // knows feed launches).
        let mut child = {
            let mut slot = self.child.lock().await;
            slot.take()
        };
        if let Some(process) = child.as_mut() {
            super::strata_process::kill_child_group(process).await;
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

    /// The Strata app's own launch path: `serve/server.py --config <run-
    /// config>` from the desktop bundle next to the resolved CLI. The
    /// run-config pins every weight/sidecar path, so readiness failure is a
    /// real error, never a silent download.
    async fn start_from_config(&self, config: &std::path::Path) -> tessari_chat_core::Result<()> {
        let missing = |what: &str| {
            tessari_chat_core::Error::Engine(format!(
                "strata bundle incomplete: {what} not found beside {}",
                self.binary.display()
            ))
        };
        let Some(control) = self.binary.parent().and_then(|dir| dir.parent()) else {
            return Err(missing("control dir"));
        };
        let server = control.join("serve/server.py");
        if !server.is_file() {
            return Err(missing("serve/server.py"));
        }
        let python_dir = control.join("python/bin");
        let python = ["python3.12", "python3.11", "python3"]
            .iter()
            .map(|name| python_dir.join(name))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| missing("python interpreter"))?;

        let base_path = config.to_path_buf();
        let base_raw = tokio::task::spawn_blocking(move || std::fs::read_to_string(base_path))
            .await
            .map_err(|e| tessari_chat_core::Error::Engine(format!("strata config read task: {e}")))?
            .map_err(|e| {
                tessari_chat_core::Error::Engine(format!("strata config read failed: {e}"))
            })?;
        let base: serde_json::Value = serde_json::from_str(&base_raw).map_err(|e| {
            tessari_chat_core::Error::Engine(format!("strata config parse failed: {e}"))
        })?;

        let (cfg_path, log_path) = self.runtime_paths();
        let derived = super::strata_config::derive_run_config(
            &base,
            &self.options,
            self.context_tokens,
            &log_path,
        )?;
        super::strata_process::write_derived_atomic(&cfg_path, &derived)
            .await
            .map_err(|e| {
                tessari_chat_core::Error::Engine(format!("strata derived write failed: {e}"))
            })?;
        let (out_file, err_file) = super::strata_process::open_log_pair(&log_path)
            .await
            .map_err(|e| {
                tessari_chat_core::Error::Engine(format!("strata log open failed: {e}"))
            })?;
        {
            let mut slot = self
                .last_log_path
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *slot = Some(log_path.clone());
        }

        let mut cmd = Command::new(&python);
        cmd.arg(&server)
            .args(["--engine", "strata", "--config"])
            .arg(&cfg_path)
            .args(["--port", &self.port.to_string(), "--no-api-key"])
            .stdin(Stdio::null())
            .stdout(Stdio::from(out_file))
            .stderr(Stdio::from(err_file))
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }
        let mut child = cmd
            .spawn()
            .map_err(|error| tessari_chat_core::Error::Engine(error.to_string()))?;
        match timeout(START_TIMEOUT, self.wait_ready()).await {
            Ok(Ok(())) => {
                *self.child.lock().await = Some(child);
                Ok(())
            }
            Ok(Err(error)) => {
                super::strata_process::kill_child_group(&mut child).await;
                let tail = super::strata_process::read_log_tail(&log_path).await;
                Err(tessari_chat_core::Error::Engine(format!(
                    "strata server failed before ready: {error}; log tail: {tail}"
                )))
            }
            Err(_) => {
                super::strata_process::kill_child_group(&mut child).await;
                let tail = super::strata_process::read_log_tail(&log_path).await;
                Err(tessari_chat_core::Error::Engine(format!(
                    "strata server did not become ready in time; log tail: {tail}"
                )))
            }
        }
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

    fn supports_images(&self) -> bool {
        super::strata_vision::install_config_supports_images(self.install_config.as_deref())
    }
}

#[cfg(test)]
#[path = "strata_tests.rs"]
mod tests;

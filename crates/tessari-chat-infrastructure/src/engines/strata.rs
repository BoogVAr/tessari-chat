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

impl StrataOptions {
    /// Validates the option values (constructor contract).
    fn validate(&self) -> tessari_chat_core::Result<()> {
        if self
            .kv
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        {
            return Err(tessari_chat_core::Error::Validation(
                "strata kv format is empty",
            ));
        }
        if let Some(tokens) = self.draft_tokens {
            if !(1..=7).contains(&tokens) {
                return Err(tessari_chat_core::Error::Validation(
                    "strata draft tokens outside 1..=7",
                ));
            }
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
}

/// Resolves the Strata control CLI: `TESSARI_CHAT_STRATA` first, then the
/// desktop app's bundled CLI (macOS), then the Terminal's install location
/// (`~/.local/bin/strata` per the Strata installer docs), then `strata` on
/// `PATH`.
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
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let terminal = home.join(".local/bin/strata");
        if terminal.is_file() {
            return Some(terminal);
        }
        #[cfg(target_os = "windows")]
        {
            let windows = home.join("AppData/Local/Programs/Strata/strata.exe");
            if windows.is_file() {
                return Some(windows);
            }
        }
    }
    // GUI launches inherit a minimal PATH (LaunchServices) — search the
    // standard locations in addition to the PATH.
    super::paths::system_binary(&["strata", "strata.exe"])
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

    /// The `strata launch` argument vector (extracted for testing).
    fn launch_args(&self) -> Vec<String> {
        let mut args = vec!["launch".to_string()];
        if let Some(size) = &self.model_size {
            args.push("--model".to_string());
            args.push(size.clone());
        } else {
            args.push("--model-path".to_string());
            args.push(self.model_path.clone());
        }
        args.extend([
            "--context".to_string(),
            self.context_tokens.to_string(),
            "--port".to_string(),
            self.port.to_string(),
            // Local-only launch managed by us: no key on loopback, same
            // default-trust level as the other local sidecars.
            "--no-api-key".to_string(),
            "--yes".to_string(),
            "--no-tui".to_string(),
        ]);
        if let Some(kv) = &self.options.kv {
            args.push("--kv".to_string());
            args.push(kv.clone());
        }
        if let Some(tokens) = self.options.draft_tokens {
            args.push("--drafting".to_string());
            args.push(
                match self.options.drafting {
                    StrataDrafting::Mtp => "mtp",
                    StrataDrafting::Dflash2 => "dflash2",
                }
                .to_string(),
            );
            args.push("--draft-tokens".to_string());
            args.push(tokens.to_string());
        }
        args
    }

    /// Starts the server (or attaches to one already answering on the port).
    pub async fn start(&self) -> tessari_chat_core::Result<()> {
        if self.probe().await {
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
            let _ = process.kill().await;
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
        let mut child = Command::new(&python)
            .arg(&server)
            .args(["--engine", "strata", "--config"])
            .arg(config)
            .args(["--port", &self.port.to_string(), "--no-api-key"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| tessari_chat_core::Error::Engine(error.to_string()))?;
        match timeout(START_TIMEOUT, self.wait_ready()).await {
            Ok(Ok(())) => {
                *self.child.lock().await = Some(child);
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
            StrataOptions::default(),
        );
        assert!(matches!(
            result,
            Err(tessari_chat_core::Error::Validation(_))
        ));
    }

    #[test]
    fn validates_option_ranges() {
        for tokens in [0, 8] {
            let result = StrataEngine::new(
                tessari_chat_types::EngineId::new("strata"),
                "/usr/bin/strata",
                "/models/pack.strata",
                47931,
                8192,
                StrataOptions {
                    kv: Some("q4_0".to_string()),
                    drafting: StrataDrafting::Mtp,
                    draft_tokens: Some(tokens),
                },
            );
            assert!(matches!(
                result,
                Err(tessari_chat_core::Error::Validation(_))
            ));
        }
        let empty_kv = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "/models/pack.strata",
            47931,
            8192,
            StrataOptions {
                kv: Some(" ".to_string()),
                drafting: StrataDrafting::Mtp,
                draft_tokens: None,
            },
        );
        assert!(matches!(
            empty_kv,
            Err(tessari_chat_core::Error::Validation(_))
        ));
    }

    #[test]
    fn launch_args_carry_accelerator_flags() {
        let engine = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "/models/pack.strata",
            47931,
            32768,
            StrataOptions {
                kv: Some("q4_0".to_string()),
                drafting: StrataDrafting::Dflash2,
                draft_tokens: Some(4),
            },
        )
        .unwrap();
        let args = engine.launch_args();
        let joined = args.join(" ");
        assert!(joined.contains("--model-path /models/pack.strata"));
        assert!(joined.contains("--context 32768"));
        assert!(joined.contains("--kv q4_0"));
        assert!(joined.contains("--drafting dflash2 --draft-tokens 4"));
        assert!(joined.contains("--no-api-key"));

        let plain = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "/models/pack.strata",
            47931,
            8192,
            StrataOptions::default(),
        )
        .unwrap();
        let plain = plain.launch_args().join(" ");
        assert!(!plain.contains("--kv"));
        assert!(!plain.contains("--drafting"));
    }

    #[test]
    fn context_window_comes_from_launch_flag() {
        let engine = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "/models/pack.strata",
            47931,
            32768,
            StrataOptions::default(),
        )
        .unwrap();
        assert_eq!(engine.context_window(), Some(32768));
        assert!(!engine.attached.load(Ordering::Acquire));
    }
}

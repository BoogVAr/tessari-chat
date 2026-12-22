//! Composition root of tessari-chat.

use std::path::PathBuf;
use std::sync::Arc;

use futures::StreamExt;
use gpui::AppContext;
use tessari_chat_core::chats::{Chat, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::{ChatId, EngineId};
use tessari_chat_ui::views::{ChatStore, LoadPreset, ModelListItem, RootView, StreamEvent};

use tessari_chat_app::Result;

/// Resolves the data root: env override, else `~/.tessari.ai/tessari-chat`.
fn data_root() -> Result<PathBuf> {
    if let Ok(custom) = std::env::var(tessari_chat_constants::DATA_ROOT_ENV) {
        if !custom.trim().is_empty() {
            return Ok(PathBuf::from(custom));
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or(tessari_chat_app::Error::NoHome)?;
    Ok(home
        .join(tessari_chat_constants::DEFAULT_DATA_ROOT)
        .join(tessari_chat_constants::DB_DIR))
}

struct StorageStore {
    chats: tessari_chat_storage::chats::ChatService,
    engine: std::sync::Arc<dyn Engine>,
    engine_id: EngineId,
    /// Embedded runtime slot; `load_model` replaces it.
    active: std::sync::Arc<tokio::sync::RwLock<ActiveEngine>>,
    discovery: tessari_chat_infrastructure::models_discovery::ModelDiscovery,
}

struct ActiveEngine {
    engine: Option<std::sync::Arc<dyn Engine>>,
    id: EngineId,
    label: String,
}

/// llama-server binary for the embedded runtime (dev default: reuse a local build).
fn llama_server_binary() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("TESSARI_CHAT_LLAMA_SERVER") {
        let path = PathBuf::from(custom);
        if path.exists() {
            return Some(path);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let candidate = home
        .join("Library/Application Support/Atomic Chat/data/llamacpp-upstream/backends/b13494/macos-arm64/build/bin/llama-server");
    candidate.exists().then_some(candidate)
}

/// Builds the active engine from configuration.
///
/// `TESSARI_CHAT_ENGINE` env var: `openai:<base_url>:<model>` connects any
/// OpenAI-compatible server (strata, atomic-chat, ollama, LM Studio, llama-server).
/// Without it, an echo fallback keeps the chat UX end-to-end.
fn configured_engine() -> (std::sync::Arc<dyn Engine>, EngineId, String) {
    let parse = std::env::var("TESSARI_CHAT_ENGINE").ok().and_then(|value| {
        let mut parts = value.splitn(3, ':');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("openai"), Some(base_url), Some(model))
                if !base_url.is_empty() && !model.is_empty() =>
            {
                Some((base_url.to_string(), model.to_string()))
            }
            _ => None,
        }
    });
    match parse {
        Some((base_url, model)) => {
            match tessari_chat_infrastructure::engines::OpenAiCompatibleEngine::new(
                EngineId::new("primary"),
                base_url.clone(),
                model.clone(),
            ) {
                Ok(engine) => (
                    std::sync::Arc::new(engine) as std::sync::Arc<dyn Engine>,
                    EngineId::new("primary"),
                    model,
                ),
                Err(error) => {
                    eprintln!("TESSARI_CHAT_ENGINE ignored: {error}");
                    echo_engine()
                }
            }
        }
        None => echo_engine(),
    }
}

fn echo_engine() -> (std::sync::Arc<dyn Engine>, EngineId, String) {
    (
        std::sync::Arc::new(tessari_chat_infrastructure::engines::EchoEngine::new(
            "No engine configured yet. Set TESSARI_CHAT_ENGINE=openai:<url>:<model> or connect one in Settings.",
        )),
        EngineId::new("echo"),
        "No model".to_string(),
    )
}

#[async_trait::async_trait]
impl ChatStore for StorageStore {
    async fn load_chats(&self) -> std::result::Result<Vec<Chat>, String> {
        self.chats
            .list_chats()
            .await
            .map_err(|error| error.to_string())
    }

    async fn create_chat(&self) -> std::result::Result<Chat, String> {
        self.chats
            .create_chat(None)
            .await
            .map_err(|error| error.to_string())
    }

    async fn append_user_message(
        &self,
        chat_id: ChatId,
        content: String,
    ) -> std::result::Result<Chat, String> {
        self.chats
            .append_message(chat_id, Role::User, content)
            .await
            .map_err(|error| error.to_string())?;
        self.chats
            .get_chat(chat_id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn engine_label(&self) -> String {
        self.active.read().await.label.clone()
    }

    async fn discover_models(&self) -> std::result::Result<Vec<ModelListItem>, String> {
        Ok(self
            .discovery
            .scan()
            .into_iter()
            .map(|model| ModelListItem {
                name: model.name,
                path: model.path.to_string_lossy().into_owned(),
                size_mb: model.size_bytes / 1_048_576,
                source: model.source.as_str(),
            })
            .collect())
    }

    async fn load_model(
        &self,
        path: String,
        preset: LoadPreset,
    ) -> std::result::Result<String, String> {
        let binary = llama_server_binary().ok_or_else(|| {
            "llama-server binary not found (set TESSARI_CHAT_LLAMA_SERVER)".to_string()
        })?;
        let placement = match preset {
            LoadPreset::Balanced => tessari_chat_core::engines::MemoryPlacement::balanced(),
            LoadPreset::FullPerformance => {
                tessari_chat_core::engines::MemoryPlacement::full_performance()
            }
            LoadPreset::LeaveRoom => {
                tessari_chat_core::engines::MemoryPlacement::leave_room_for_my_work()
            }
        };
        let port: u16 = std::env::var("TESSARI_CHAT_PORT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(47931);
        let label = PathBuf::from(&path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "model".to_string());
        let engine = tessari_chat_infrastructure::engines::LlamaCppEngine::new(
            EngineId::new("embedded"),
            binary,
            &path,
            port,
        )
        .map_err(|error| error.to_string())?
        .with_placement(placement);
        engine.start().await.map_err(|error| error.to_string())?;
        let mut active = self.active.write().await;
        active.engine = Some(std::sync::Arc::new(engine));
        active.id = EngineId::new("embedded");
        active.label = label.clone();
        Ok(label)
    }

    fn stream_reply(
        &self,
        chat_id: ChatId,
        content: String,
    ) -> futures::stream::BoxStream<'static, std::result::Result<StreamEvent, String>> {
        let chats = self.chats.clone();
        let fallback = (self.engine.clone(), self.engine_id.clone());
        let active_slot = self.active.clone();
        Box::pin(futures::stream::once(async move {
            let (engine, engine_id) = {
                let active = active_slot.read().await;
                match &active.engine {
                    Some(engine) => (engine.clone(), active.id.clone()),
                    None => fallback,
                }
            };
            chats
                .append_message(chat_id, Role::User, content)
                .await
                .map_err(|error| error.to_string())?;
            let chat = chats
                .get_chat(chat_id)
                .await
                .map_err(|error| error.to_string())?;
            let model = chat.title().to_string();
            let request = ChatRequest::new(chat_id, engine_id, chat.messages().to_vec(), model)
                .map_err(|error| error.to_string())?;
            let events: Vec<std::result::Result<StreamEvent, String>> = engine
                .stream_chat(request)
                .map(|event| match event {
                    Ok(EngineEvent::Token { delta }) => Ok(StreamEvent::Token(delta)),
                    Ok(EngineEvent::Usage {
                        prompt_tokens,
                        completion_tokens,
                    }) => Ok(StreamEvent::Usage {
                        prompt_tokens,
                        completion_tokens,
                    }),
                    Ok(EngineEvent::Done) => Err("__done__".to_string()),
                    Err(error) => Err(error.to_string()),
                })
                .collect()
                .await;
            let mut text = String::new();
            for event in &events {
                if let Ok(StreamEvent::Token(delta)) = event {
                    text.push_str(delta);
                }
            }
            if !text.trim().is_empty() {
                chats
                    .append_message(chat_id, Role::Assistant, text)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            let chat = chats
                .get_chat(chat_id)
                .await
                .map_err(|error| error.to_string())?;
            Ok(StreamEvent::Chat(chat))
        }))
    }
}

fn main() -> Result<()> {
    // Composition order: tracing -> config/data root -> storage -> context -> UI.
    tessari_chat_observability::init();

    // Storage opens before the UI: it needs the tokio runtime, not the display.
    let root = data_root().unwrap_or_else(|_| PathBuf::from("/tmp/tessari-chat-dev"));
    if let Some(parent) = root.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let storage = tessari_chat_runtime()
        .block_on(tessari_chat_storage::Storage::open_tessarikv(&root))
        .unwrap_or_else(|error| {
            eprintln!("storage open failed: {error}; falling back to in-memory");
            tessari_chat_runtime()
                .block_on(tessari_chat_storage::Storage::in_memory())
                .unwrap_or_else(|error| panic!("no storage available: {error}"))
        });
    let (engine, engine_id, engine_label) = configured_engine();
    let store = Arc::new(StorageStore {
        chats: storage.chats(),
        engine: engine.clone(),
        engine_id: engine_id.clone(),
        active: std::sync::Arc::new(tokio::sync::RwLock::new(ActiveEngine {
            engine: Some(engine),
            id: engine_id,
            label: engine_label,
        })),
        discovery: tessari_chat_infrastructure::models_discovery::ModelDiscovery::default()
            .with_folder("/opt/work/llms/strata/models"),
    });

    gpui_platform::application().run(move |cx: &mut gpui::App| {
        gpui_component::init(cx);
        let bounds = gpui::Bounds::new(
            gpui::point(gpui::px(120.0), gpui::px(90.0)),
            gpui::size(gpui::px(1280.0), gpui::px(840.0)),
        );
        cx.open_window(
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(gpui::SharedString::from("tessari-chat")),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| RootView::new(store, window, cx)),
        )
        .detach();
    });
    Ok(())
}

fn tessari_chat_runtime() -> &'static tokio::runtime::Runtime {
    use std::sync::OnceLock;
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

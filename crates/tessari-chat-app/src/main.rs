//! Composition root of tessari-chat.

use std::path::PathBuf;
use std::sync::Arc;

use futures::StreamExt;
use gpui::AppContext;
use tessari_chat_core::chats::{Chat, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::{ChatId, EngineId};
use tessari_chat_ui::views::{ChatStore, RootView, StreamEvent};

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
    engine_label: String,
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
        self.engine_label.clone()
    }

    fn stream_reply(
        &self,
        chat_id: ChatId,
        content: String,
    ) -> futures::stream::BoxStream<'static, std::result::Result<StreamEvent, String>> {
        let chats = self.chats.clone();
        let engine = self.engine.clone();
        let engine_id = self.engine_id.clone();
        Box::pin(futures::stream::once(async move {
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
        engine,
        engine_id,
        engine_label,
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

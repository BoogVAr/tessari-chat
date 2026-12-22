//! Composition root of tessari-chat.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::AppContext;
use tessari_chat_core::chats::{Chat, Role};
use tessari_chat_types::ChatId;
use tessari_chat_ui::views::{ChatStore, RootView};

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
    let store = Arc::new(StorageStore {
        chats: storage.chats(),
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

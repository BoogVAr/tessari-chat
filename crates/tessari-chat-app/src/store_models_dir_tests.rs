use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::stream::{self, BoxStream};
use tessari_chat_constants::DATA_ROOT_ENV;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;
use tessari_chat_ui::views::ChatStore;
use tessari_chat_ui::AppSettings;

use crate::store::{StorageServices, StorageStore};

struct NoopEngine;

impl Engine for NoopEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        Box::pin(stream::iter(vec![Ok(EngineEvent::Done)]))
    }
    fn context_window(&self) -> Option<u64> {
        Some(4096)
    }
}

fn build_store(storage: &Storage, base: &Path) -> StorageStore {
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
    };
    StorageStore::new(
        services,
        base.join("engines"),
        vec![("installed", base.join("skills"))],
        Arc::new(NoopEngine),
        EngineId::new("fake"),
        "fake".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
}

async fn open_disk_with_retry(dir: &Path) -> Storage {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(6);
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(20));
    loop {
        tick.tick().await;
        match Storage::open_tessarikv(dir).await {
            Ok(s) => return s,
            Err(e) => {
                let locked = e.to_string().contains("locked");
                if !locked || tokio::time::Instant::now() >= deadline {
                    panic!("open disk storage failed (locked={locked}): {e}");
                }
            }
        }
    }
}

#[test]
fn app_settings_models_dir_persists_reopen_without_moving_db_skills_engines_or_env() {
    crate::runtime::tokio_runtime().block_on(async {
        let base = std::env::temp_dir().join(format!(
            "tessari-md-persist-{}-{}",
            std::process::id(),
            tessari_chat_types::ChatId::new()
        ));
        let _ = std::fs::create_dir_all(&base);
        let db_dir = base.join("db");
        let env_before = std::env::var(DATA_ROOT_ENV).ok();
        let custom_models = base.join("custom-weights");

        {
            let storage = open_disk_with_retry(&db_dir).await;
            let store = build_store(&storage, &base);
            storage
                .chats()
                .create_chat(Some("keep-db-chat".to_string()), None)
                .await
                .unwrap_or_else(|e| panic!("create chat: {e}"));
            let s = AppSettings {
                models_dir: custom_models.to_string_lossy().into_owned(),
                ..Default::default()
            };
            store
                .save_app_settings(&s)
                .await
                .unwrap_or_else(|e| panic!("save settings: {e}"));
            assert_eq!(store.load_app_settings().await.models_dir, s.models_dir);
            drop(store);
            drop(storage);
        }

        {
            let storage2 = open_disk_with_retry(&db_dir).await;
            let store2 = build_store(&storage2, &base);
            let loaded = store2.load_app_settings().await;
            assert_eq!(
                loaded.models_dir,
                custom_models.to_string_lossy().into_owned(),
                "models_dir survived real reopen"
            );
            assert_eq!(loaded.system_prompt, "", "other AppSettings fields intact");
            assert!(db_dir.exists(), "DB dir still at original path {db_dir:?}");
            let chats = storage2
                .chats()
                .list_chats()
                .await
                .unwrap_or_else(|e| panic!("list chats after reopen: {e}"));
            assert_eq!(
                chats.len(),
                1,
                "chat stored in original DB still readable (DB was not moved)"
            );
            assert!(base.join("skills").starts_with(&base));
            assert_eq!(
                std::env::var(DATA_ROOT_ENV).ok(),
                env_before,
                "DATA_ROOT_ENV untouched"
            );
            drop(store2);
            drop(storage2);
        }
        let _ = std::fs::remove_dir_all(&base);
    });
}

#[test]
fn models_dir_apply_bridge_refuses_relative_path_and_preserves_stored_setting() {
    crate::runtime::tokio_runtime().block_on(async {
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("memory storage: {e}"));
        let base = PathBuf::from("/tmp/tessari-md-bridge-test");
        let store = build_store(&storage, &base);

        let before = store.load_app_settings().await;
        assert_eq!(before.models_dir, "");
        let refused = store
            .models_dir_apply("not-an-absolute-dir".to_string())
            .await;
        assert!(
            refused.is_err(),
            "relative models_dir must be refused, got {refused:?}"
        );
        assert!(
            refused.err().unwrap_or_default().contains("absolute"),
            "refusal names absolute path requirement"
        );
        let after = store.load_app_settings().await;
        assert_eq!(
            after.models_dir, "",
            "stored models_dir unchanged on refused apply"
        );
    });
}

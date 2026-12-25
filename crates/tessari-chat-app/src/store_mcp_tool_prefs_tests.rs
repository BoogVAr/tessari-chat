use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, BoxStream};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;
use tessari_chat_ui::views::ChatStore;

use crate::mcp_manager_fixtures::MGR_PY;
use crate::mcp_tool_prefs::{McpToolPrefs, MCP_TOOL_PREFS_KEY};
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
        Some(8192)
    }
}

static N: AtomicU64 = AtomicU64::new(1);

async fn make_store_for_dir(root: std::path::PathBuf) -> (StorageStore, Storage) {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("in-memory storage failed: {e}"));
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let store = StorageStore::new(
        services,
        root.join("engines"),
        Vec::new(),
        Arc::new(NoopEngine),
        EngineId::new("fake"),
        "fake".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    );
    (store, storage)
}

#[test]
fn tool_prefs_bridge_persists_disabled_tools_per_server_and_prunes_empty() {
    let _global_shutdown_guard =
        futures::executor::block_on(crate::b6_support::global_shutdown_test_serial().lock());
    futures::executor::block_on(async {
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("tessari-mcp-prefs-test-{}-{n}", std::process::id()));
        let (store, storage) = make_store_for_dir(root).await;

        let map1 = store
            .mcp_set_tool_enabled("srv-a".to_string(), "echo".to_string(), false)
            .await
            .unwrap_or_else(|e| panic!("disable echo: {e}"));
        assert!(map1
            .get("srv-a")
            .map(|s| s.contains("echo"))
            .unwrap_or(false));

        let _ = store
            .mcp_set_tool_enabled("srv-b".to_string(), "ping".to_string(), false)
            .await
            .unwrap_or_else(|e| panic!("disable ping: {e}"));
        let map_both = store
            .mcp_disabled_tools_map()
            .await
            .unwrap_or_else(|e| panic!("map: {e}"));
        assert!(map_both
            .get("srv-a")
            .map(|s| s.contains("echo"))
            .unwrap_or(false));
        assert!(map_both
            .get("srv-b")
            .map(|s| s.contains("ping"))
            .unwrap_or(false));

        // Stored as typed JSON in SettingsService under exact versioned key.
        let stored = storage
            .settings()
            .get::<McpToolPrefs>(MCP_TOOL_PREFS_KEY)
            .await
            .unwrap_or_else(|e| panic!("settings get: {e}"))
            .unwrap_or_else(|| panic!("prefs key persisted in settings DB"));
        assert_eq!(stored.disabled, map_both);

        let map_a_clear = store
            .mcp_set_tool_enabled("srv-a".to_string(), "echo".to_string(), true)
            .await
            .unwrap_or_else(|e| panic!("enable echo: {e}"));
        assert!(
            !map_a_clear.contains_key("srv-a"),
            "empty server set pruned after re-enable"
        );
        assert!(
            map_a_clear
                .get("srv-b")
                .map(|s| s.contains("ping"))
                .unwrap_or(false),
            "other server untouched"
        );

        let _ = store.shutdown().await;
    });
}

#[test]
fn call_tool_by_route_honors_db_timeout_ms_on_hanging_tools_call() {
    let _global_shutdown_guard =
        futures::executor::block_on(crate::b6_support::global_shutdown_test_serial().lock());
    crate::runtime::tokio_runtime().block_on(async {
        let storage = Storage::in_memory().await.unwrap_or_else(|e| panic!("storage: {e}"));
        let dir = std::env::temp_dir().join(format!("tessari-mcp-timeout-test-{}", tessari_chat_types::ChatId::new()));
        let _ = std::fs::create_dir_all(&dir);
        let script = dir.join("fixture.py");
        let log = dir.join("events.log");
        // Hang on tools/call for tool t0 by continuing outer loop without answering.
        let py_src = MGR_PY.replace(
            "        log(\"tools_call\", name=params.get(\"name\"))\n",
            "        log(\"tools_call\", name=params.get(\"name\"))\n        if params.get(\"name\") == \"t0\":\n            continue\n",
        );
        assert!(py_src.contains("if params.get(\"name\") == \"t0\":"), "fixture hang patch applied");
        std::fs::write(&script, py_src).unwrap_or_else(|e| panic!("write py: {e}"));
        std::fs::write(&log, b"").unwrap_or_else(|e| panic!("touch log: {e}"));

        let py_bin = if cfg!(target_os = "windows") { "python".to_string() } else { "python3".to_string() };
        let draft = tessari_chat_types::McpServerDraft {
            name: "timeout-srv".to_string(),
            transport: tessari_chat_types::McpTransport::Stdio,
            command: Some(py_bin),
            args: vec!["-u".to_string(), script.to_string_lossy().into_owned(), "healthy_modern".to_string(), log.to_string_lossy().into_owned()],
            enabled: true,
            timeout_ms: Some(500),
            ..Default::default()
        };
        let rec_view = storage.mcp_servers().create(draft).await.unwrap_or_else(|e| panic!("create: {e}"));
        let mgr = Arc::new(crate::mcp_manager::McpManager::new(storage.mcp_servers()));
        let h = mgr.healthcheck(&rec_view.id).await.unwrap_or_else(|e| panic!("hc: {e}"));
        assert_eq!(h.state, crate::mcp_manager::McpHealthState::Connected, "fixture Connected");

        let (watch_tx, watch_rx) = tokio::sync::watch::channel(false);
        let _ = watch_tx;
        let t0 = std::time::Instant::now();
        let res = tokio::time::timeout(
            Duration::from_secs(8),
            mgr.call_tool_by_route("timeout-srv", "t0", serde_json::json!({}), None, watch_rx),
        ).await;
        let elapsed = t0.elapsed();
        mgr.shutdown().await.ok();

        match res {
            Ok(Ok(_)) => panic!("hanging tools/call unexpectedly returned Ok"),
            Ok(Err(e)) => {
                assert!(elapsed < Duration::from_secs(5), "500ms timeout_ms must fire well under 5s, took {elapsed:?} (err {e})");
            }
            Err(_) => panic!("tools/call ignored DB timeout_ms=500 and exceeded outer 8s cap"),
        }
    });
}

//! Unit tests for one-click tool bridge on temp directories (never real ~/.claude or ~/.codex).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use futures::stream::{self, BoxStream};
use serde_json::Value;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::EngineId;

use super::{bridge, StorageServices, StorageStore};
use tessari_chat_storage::Storage;

struct WinEngine(Option<u64>);

impl Engine for WinEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        Box::pin(stream::iter(vec![Ok(EngineEvent::Done)]))
    }
    fn context_window(&self) -> Option<u64> {
        self.0
    }
}

static CNT: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let n = CNT.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "tessari-bridge-tools-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&p);
    p
}

async fn make_store_with_ctx(ctx: Option<u64>) -> (StorageStore, PathBuf) {
    let storage = Storage::in_memory().await.expect("storage");
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let root = temp_dir("root");
    let store = StorageStore::new(
        services,
        root.join("engines"),
        Vec::new(),
        Arc::new(WinEngine(ctx)),
        EngineId::new("fake"),
        "bridge-model".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    );
    // Persist port 0 so listener chooses an ephemeral port and bridge must use real bound port.
    storage
        .settings()
        .set(
            "server_settings",
            &tessari_chat_infrastructure::server::ServerSettings {
                port: 0,
                ..Default::default()
            },
        )
        .await
        .expect("set port 0 settings");
    (store, root)
}

async fn call_connect(
    store: &StorageStore,
    claude: &Path,
    codex: &Path,
    tool: &str,
    over: bool,
) -> Result<tessari_chat_ui::ToolConnectOutcome, String> {
    let mgr = store.server_manager.clone();
    let settings_service = store.services.settings.clone();
    let active = store.active.clone();
    let cl = claude.to_path_buf();
    let xd = codex.to_path_buf();
    let t = tool.to_string();
    bridge(async move {
        crate::server_bridge::connect_tool_with_dirs(
            &mgr,
            &settings_service,
            &active,
            cl,
            xd,
            &t,
            over,
        )
        .await
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bridge_connect_writes_real_port_and_disconnect_restores_temp() {
    let (store, root) = make_store_with_ctx(Some(32768)).await;
    let claude = temp_dir("claude");
    let codex = temp_dir("codex");

    let out = call_connect(&store, &claude, &codex, "claude-code", false)
        .await
        .expect("claude connect bridge");
    assert!(out.connected && out.conflict.is_none());
    let snap = out.snapshot.expect("snapshot returned");
    let real_port = snap.status.port;
    assert!(real_port > 0, "ephemeral real bound port reported, not 0");

    let text = std::fs::read_to_string(claude.join("settings.json")).expect("settings written");
    let v: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(
        v["env"]["ANTHROPIC_BASE_URL"].as_str(),
        Some(format!("http://127.0.0.1:{real_port}").as_str()),
        "connector wrote real bound listener URL"
    );

    let cout = call_connect(&store, &claude, &codex, "codex", false)
        .await
        .expect("codex connect bridge");
    assert!(cout.connected);
    let profile = std::fs::read_to_string(codex.join("tessari-chat.config.toml")).expect("profile");
    assert!(
        profile.contains(&format!("http://127.0.0.1:{real_port}/v1")),
        "codex base_url has /v1 and real port: {profile}"
    );
    assert!(
        !codex.join("config.toml").exists(),
        "base config.toml never created"
    );

    // Guide tool never writes files or pretends connection.
    let before_files = std::fs::read_dir(&codex).map(|it| it.count()).unwrap_or(0);
    let g = call_connect(&store, &claude, &codex, "goose", false).await;
    assert!(g.is_err(), "Guide tool refused by connect API");
    assert_eq!(
        std::fs::read_dir(&codex).map(|it| it.count()).unwrap_or(0),
        before_files
    );

    crate::server_bridge::disconnect_tool_with_dirs(claude.clone(), codex.clone(), "claude-code")
        .await
        .expect("disconnect claude");
    crate::server_bridge::disconnect_tool_with_dirs(claude.clone(), codex.clone(), "codex")
        .await
        .expect("disconnect codex");
    assert!(
        !claude.join("settings.json").exists(),
        "new settings file removed on disconnect"
    );
    assert!(
        !codex.join("tessari-chat.config.toml").exists(),
        "profile removed on disconnect"
    );

    let _global_shutdown_guard = crate::b6_support::global_shutdown_test_serial()
        .lock()
        .await;
    store.shutdown().await.expect("shutdown");
    for d in [root, claude, codex] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bridge_codex_model_context_and_typed_conflict() {
    let (store, root) = make_store_with_ctx(Some(8192)).await;
    let claude = temp_dir("claude-min");
    let codex = temp_dir("codex-min");

    // Context window 8192 below 32768 minimum for claude-code: refused BEFORE writing file.
    let err = call_connect(&store, &claude, &codex, "claude-code", false).await;
    let msg = err.expect_err("small context refused");
    assert!(
        msg.contains("8192") && msg.contains("32768"),
        "named context message: {msg}"
    );
    assert!(
        !claude.join("settings.json").exists(),
        "no file written on min_context refusal"
    );

    // Codex requires a loaded active model.
    {
        let mut slot = store.active.write().await;
        slot.engine = None;
    }
    let err_c = call_connect(&store, &claude, &codex, "codex", false).await;
    assert!(err_c.is_err(), "Codex refused with no model loaded");
    assert!(!codex.join("tessari-chat.config.toml").exists());

    // Restore larger window and test typed foreign URL conflict -> override -> restore.
    {
        let mut slot = store.active.write().await;
        slot.engine = Some(Arc::new(WinEngine(Some(65536))));
    }
    let fcfg = claude.join("settings.json");
    std::fs::create_dir_all(&claude).expect("mkdir claude");
    std::fs::write(
        &fcfg,
        "{\"env\":{\"ANTHROPIC_BASE_URL\":\"https://api.anthropic.com\"}}",
    )
    .expect("seed foreign");

    let conflict_out = call_connect(&store, &claude, &codex, "claude-code", false)
        .await
        .expect("conflict outcome returned as typed Ok, not string-matched Err");
    assert!(!conflict_out.connected && conflict_out.conflict.is_some());
    assert_eq!(
        std::fs::read_to_string(&fcfg).unwrap_or_default(),
        "{\"env\":{\"ANTHROPIC_BASE_URL\":\"https://api.anthropic.com\"}}",
        "foreign config untouched until user explicitly overrides"
    );

    let forced = call_connect(&store, &claude, &codex, "claude-code", true)
        .await
        .expect("override connect");
    assert!(forced.connected);
    crate::server_bridge::disconnect_tool_with_dirs(claude.clone(), codex.clone(), "claude-code")
        .await
        .expect("disconnect after override");
    let restored: Value = serde_json::from_str(&std::fs::read_to_string(&fcfg).unwrap_or_default())
        .unwrap_or(Value::Null);
    assert_eq!(
        restored["env"]["ANTHROPIC_BASE_URL"], "https://api.anthropic.com",
        "Disconnect restores original foreign URL"
    );

    let _global_shutdown_guard = crate::b6_support::global_shutdown_test_serial()
        .lock()
        .await;
    store.shutdown().await.expect("shutdown");
    for d in [root, claude, codex] {
        let _ = std::fs::remove_dir_all(d);
    }
}

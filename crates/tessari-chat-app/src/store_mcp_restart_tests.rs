//! Restart persistence, immediate activation and startup connect bridge tests for MCP.
//! Uses on-disk TessariKV temp dirs and loopback HTTP fixtures only (no external network, no npx/uvx).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, BoxStream};
use serde_json::{json, Value};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_infrastructure::mcp::stdio::StdioTimeouts;
use tessari_chat_storage::Storage;
use tessari_chat_types::{EngineId, McpTransport};
use tessari_chat_ui::mcp_state::McpFormDraft;
use tessari_chat_ui::views::ChatStore;

use crate::mcp_manager::McpManager;
use crate::mcp_manager_http_fixture::{LHttpReq, LHttpResp, LoopbackHttp};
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

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_dir() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("tessari-mcp-restart-{}-{n}", std::process::id()))
}

fn fast_timeouts() -> StdioTimeouts {
    StdioTimeouts {
        probe: Duration::from_millis(500),
        init: Duration::from_millis(1_000),
        list: Duration::from_millis(500),
        call: Duration::from_secs(2),
        close_grace: Duration::from_millis(120),
    }
}

fn mcp_fixture() -> LoopbackHttp {
    LoopbackHttp::start(|r: &LHttpReq| {
        let method = r.json.get("method").and_then(Value::as_str).unwrap_or("");
        let id = r.json.get("id").and_then(Value::as_u64).unwrap_or(0);
        match method {
            "server/discover" => LHttpResp::json(
                200,
                &json!({"jsonrpc":"2.0","id":id,"result":{"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}}}),
            ),
            "initialize" => LHttpResp::json(
                200,
                &json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"loop","version":"1"}}}),
            ),
            "notifications/initialized" => LHttpResp::status_only(202),
            "tools/list" => LHttpResp::json(
                200,
                &json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"echo_one","inputSchema":{"type":"object"}},{"name":"echo_two","inputSchema":{"type":"object"}}]}}),
            ),
            _ => LHttpResp::json(200, &json!({"jsonrpc":"2.0","id":id,"result":{}})),
        }
    })
}

async fn open_disk_storage(db_dir: &Path) -> Storage {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut ticker = tokio::time::interval(Duration::from_millis(25));
    loop {
        ticker.tick().await;
        match Storage::open_tessarikv(db_dir).await {
            Ok(s) => return s,
            Err(e) => {
                if std::time::Instant::now() >= deadline {
                    panic!("disk storage open failed: {e}");
                }
            }
        }
    }
}

struct OpenedStore {
    store: StorageStore,
    storage: Storage,
    oauth_calls: Arc<AtomicU64>,
}

async fn open_store_at(root: &Path) -> OpenedStore {
    let db_dir = root.join("db");
    let _ = std::fs::create_dir_all(&db_dir);
    let storage = open_disk_storage(&db_dir).await;
    let mcp_svc = storage.mcp_servers();
    let mgr = McpManager::new(mcp_svc).with_timeouts(fast_timeouts());
    let oauth_calls = Arc::new(AtomicU64::new(0));
    let counter_for_opener = oauth_calls.clone();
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
    )
    .with_mcp_manager(mgr)
    .with_mcp_oauth_opener(move |_url: &str| {
        counter_for_opener.fetch_add(1, Ordering::Relaxed);
    });
    OpenedStore {
        store,
        storage,
        oauth_calls,
    }
}

fn http_form(name: &str, url: &str, enabled: bool) -> McpFormDraft {
    McpFormDraft {
        name: name.to_string(),
        transport: McpTransport::Http,
        url: url.to_string(),
        enabled,
        protocol: "auto".to_string(),
        ..McpFormDraft::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_save_enabled_creates_connected_row_without_second_click() {
    let root = next_dir();
    let fx = mcp_fixture();
    {
        let opened = open_store_at(&root).await;
        let rows = opened
            .store
            .mcp_save(http_form("enabled-at-create", &fx.url("/mcp"), true))
            .await
            .unwrap_or_else(|e| panic!("mcp_save failed: {e}"));
        let row = rows
            .iter()
            .find(|r| r.name == "enabled-at-create")
            .unwrap_or_else(|| panic!("created row missing"));
        assert!(row.enabled, "saved enabled row must carry enabled=true");
        assert_eq!(
            row.status_label, "Connected",
            "enabled save must connect immediately without second click; got status_line={}",
            row.status_line
        );
        assert_eq!(
            opened.oauth_calls.load(Ordering::Relaxed),
            0,
            "MCP add/save must never open OAuth browser"
        );
        drop(opened.store);
        drop(opened.storage);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_save_edit_of_enabled_server_stays_connected_not_disabled() {
    let root = next_dir();
    let fx = mcp_fixture();
    {
        let opened = open_store_at(&root).await;
        let rows = opened
            .store
            .mcp_save(http_form("edit-keeps-live", &fx.url("/mcp"), false))
            .await
            .unwrap_or_else(|e| panic!("create failed: {e}"));
        let id = rows[0].id.clone();
        let after_enable = opened
            .store
            .mcp_set_enabled(id.clone(), true)
            .await
            .unwrap_or_else(|e| panic!("set_enabled failed: {e}"));
        assert_eq!(
            after_enable[0].status_label, "Connected",
            "precondition connected"
        );

        let mut edit = http_form("edit-keeps-live", &fx.url("/mcp"), true);
        edit.editing_id = Some(id.clone());
        edit.timeout_ms = "9000".to_string();
        let edited = opened
            .store
            .mcp_save(edit)
            .await
            .unwrap_or_else(|e| panic!("edit failed: {e}"));
        assert!(edited[0].enabled, "edit must preserve enabled=true");
        assert_eq!(edited[0].timeout_ms, Some(9000));
        assert_eq!(
            edited[0].status_label, "Connected",
            "editing an enabled server must reconnect it, never leave Disabled health"
        );
        drop(opened.store);
        drop(opened.storage);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_disk_reopen_preserves_rows_and_startup_connect_restores_active() {
    let root = next_dir();
    let fx = mcp_fixture();
    let enabled_id;
    {
        let opened = open_store_at(&root).await;
        let rows = opened
            .store
            .mcp_save(http_form("persist-enabled", &fx.url("/mcp"), false))
            .await
            .unwrap_or_else(|e| panic!("create enabled row failed: {e}"));
        enabled_id = rows[0].id.clone();
        let on = opened
            .store
            .mcp_set_enabled(enabled_id.clone(), true)
            .await
            .unwrap_or_else(|e| panic!("enable failed: {e}"));
        assert_eq!(on[0].status_label, "Connected");
        let off = opened
            .store
            .mcp_save(http_form("persist-disabled", &fx.url("/mcp"), false))
            .await
            .unwrap_or_else(|e| panic!("create disabled row failed: {e}"));
        assert_eq!(off.len(), 2);
        drop(opened.store);
        drop(opened.storage);
        drop(opened.oauth_calls);
    }

    {
        let opened2 = open_store_at(&root).await;
        let before = opened2
            .store
            .mcp_list()
            .await
            .unwrap_or_else(|e| panic!("mcp_list after reopen failed: {e}"));
        assert_eq!(before.len(), 2, "both rows survive real TessariKV reopen");
        let before_enabled = before
            .iter()
            .find(|r| r.id == enabled_id)
            .unwrap_or_else(|| panic!("enabled row missing after reopen"));
        assert!(before_enabled.enabled, "DB enabled flag survives reopen");

        opened2
            .store
            .connect_enabled_mcp()
            .await
            .unwrap_or_else(|e| panic!("connect_enabled_mcp failed: {e}"));
        let after = opened2
            .store
            .mcp_list()
            .await
            .unwrap_or_else(|e| panic!("mcp_list after startup connect failed: {e}"));
        let on_row = after
            .iter()
            .find(|r| r.id == enabled_id)
            .unwrap_or_else(|| panic!("enabled row missing after connect"));
        let off_row = after
            .iter()
            .find(|r| r.name == "persist-disabled")
            .unwrap_or_else(|| panic!("disabled row missing after connect"));
        assert_eq!(
            on_row.status_label, "Connected",
            "startup connect must bring enabled server to live Connected state"
        );
        assert!(
            on_row.status_line.contains("2 tools"),
            "tools listed: {}",
            on_row.status_line
        );
        assert!(!off_row.enabled, "disabled row must stay disabled");
        assert_eq!(off_row.status_label, "Disabled");

        let offered = opened2.store.mcp_manager().connected_tools_snapshot().await;
        assert!(
            !offered.is_empty(),
            "connected MCP tools must be available for the model offer after startup connect"
        );
        assert_eq!(
            opened2.oauth_calls.load(Ordering::Relaxed),
            0,
            "startup connect must never open OAuth browser"
        );
        drop(opened2.store);
        drop(opened2.storage);
        drop(opened2.oauth_calls);
    }
    let _ = std::fs::remove_dir_all(&root);
}

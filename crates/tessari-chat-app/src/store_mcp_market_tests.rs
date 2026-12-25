use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use futures::stream::{self, BoxStream};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_storage::Storage;
use tessari_chat_types::{EngineId, McpAuthMode};
use tessari_chat_ui::mcp_market::{catalog_entry_draft, MCP_CATALOG, MCP_PATH_ARG_KEY};
use tessari_chat_ui::views::ChatStore;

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

async fn make_store() -> (StorageStore, Storage) {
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
    let n = N.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "tessari-mcp-market-test-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&root);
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

fn entry_by_id(id: &str) -> &'static tessari_chat_ui::mcp_market::McpCatalogEntry {
    MCP_CATALOG
        .iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("catalog entry {id} exists"))
}

#[test]
fn market_catalog_draft_persists_masked_without_spawning_and_refuses_duplicates() {
    // User-facing Market Add enables immediately (covered on loopback HTTP in store_mcp_restart_tests).
    // This storage-only test proves draft.enabled is true on every catalog entry, then persists with
    // enabled=false so npx/uvx binaries never spawn during pure persistence checks.
    fn storage_only(
        draft: tessari_chat_ui::mcp_state::McpFormDraft,
    ) -> tessari_chat_ui::mcp_state::McpFormDraft {
        let mut d = draft;
        assert!(
            d.enabled,
            "Market catalog draft must be enabled for one-click activation"
        );
        d.enabled = false;
        d
    }

    let _global_shutdown_guard =
        futures::executor::block_on(crate::b6_support::global_shutdown_test_serial().lock());
    futures::executor::block_on(async {
        let (store, storage) = make_store().await;

        // 1. Catalog draft enables by default; disabled storage save spawns nothing.
        let mem = entry_by_id("memory");
        let d_mem_raw =
            catalog_entry_draft(mem, &BTreeMap::new()).unwrap_or_else(|e| panic!("draft: {e}"));
        let d_mem = storage_only(d_mem_raw);
        let rows = store
            .mcp_save(d_mem.clone())
            .await
            .unwrap_or_else(|e| panic!("save mem: {e}"));
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].enabled && rows[0].command.as_deref() == Some("npx"));

        // 2. Duplicate name refused with exact duplicate error and row count unchanged.
        let dup_err = store
            .mcp_save(d_mem)
            .await
            .expect_err("duplicate catalog name must be refused by service");
        assert!(
            dup_err.contains("already exists") && dup_err.contains("memory"),
            "named duplicate refusal, got {dup_err}"
        );
        let listed = store
            .mcp_list()
            .await
            .unwrap_or_else(|e| panic!("list: {e}"));
        assert_eq!(listed.len(), 1, "failed duplicate leaves exactly 1 row");

        // 3. Brave masked API key stored raw in DB, never stored as literal "****", view masked.
        let brave = entry_by_id("brave-search");
        let mut vals = BTreeMap::new();
        vals.insert(
            "BRAVE_API_KEY".to_string(),
            "brave-raw-secret-777".to_string(),
        );
        let d_brave = storage_only(
            catalog_entry_draft(brave, &vals).unwrap_or_else(|e| panic!("brave draft: {e}")),
        );
        let rows2 = store
            .mcp_save(d_brave)
            .await
            .unwrap_or_else(|e| panic!("save brave: {e}"));
        assert_eq!(rows2.len(), 2);
        let b_row = rows2
            .iter()
            .find(|r| r.name == "brave-search")
            .unwrap_or_else(|| panic!("brave row"));
        assert!(!b_row.enabled);
        assert_eq!(
            b_row.env.get("BRAVE_API_KEY").map(String::as_str),
            Some("****"),
            "UI row env masked"
        );
        let rec = storage
            .mcp_servers()
            .get_record(&b_row.id)
            .await
            .unwrap_or_else(|e| panic!("get_record: {e}"))
            .unwrap_or_else(|| panic!("brave record present"));
        assert!(!rec.enabled);
        assert_eq!(
            rec.env.get("BRAVE_API_KEY").map(String::as_str),
            Some("brave-raw-secret-777"),
            "DB stores real secret, never mask placeholder"
        );

        // 4. GitHub OAuth remote draft valid, persisted without opening browser or tokens.
        let gh = entry_by_id("github");
        let d_gh = storage_only(
            catalog_entry_draft(gh, &BTreeMap::new()).unwrap_or_else(|e| panic!("gh draft: {e}")),
        );
        let rows3 = store
            .mcp_save(d_gh)
            .await
            .unwrap_or_else(|e| panic!("save gh: {e}"));
        let gh_row = rows3
            .iter()
            .find(|r| r.name == "github")
            .unwrap_or_else(|| panic!("gh row"));
        assert!(!gh_row.enabled && gh_row.auth_mode == McpAuthMode::OAuth);

        // Filesystem path arg persisted verbatim as last arg.
        let fs = entry_by_id("filesystem");
        let mut fvals = BTreeMap::new();
        fvals.insert(MCP_PATH_ARG_KEY.to_string(), "/tmp".to_string());
        let d_fs = storage_only(
            catalog_entry_draft(fs, &fvals).unwrap_or_else(|e| panic!("fs draft: {e}")),
        );
        let rows4 = store
            .mcp_save(d_fs)
            .await
            .unwrap_or_else(|e| panic!("save fs: {e}"));
        let fs_row = rows4
            .iter()
            .find(|r| r.name == "filesystem")
            .unwrap_or_else(|| panic!("fs row"));
        assert_eq!(
            fs_row.args,
            vec!["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        );
        assert!(!fs_row.enabled);

        // All 15 catalog entries produce valid enabled-by-default drafts that persist safely.
        let count_before = rows4.len();
        let mut saved_all = count_before;
        for e in MCP_CATALOG {
            if ["memory", "brave-search", "github", "filesystem"].contains(&e.id) {
                continue;
            }
            let mut vals = BTreeMap::new();
            for s in e.env_secrets {
                vals.insert(s.key.to_string(), format!("secret-for-{}", s.key));
            }
            if e.path_arg_label.is_some() {
                vals.insert(MCP_PATH_ARG_KEY.to_string(), "/tmp".to_string());
            }
            let d = storage_only(
                catalog_entry_draft(e, &vals).unwrap_or_else(|er| panic!("draft {}: {er}", e.id)),
            );
            let r = store
                .mcp_save(d)
                .await
                .unwrap_or_else(|er| panic!("save {}: {er}", e.id));
            saved_all = r.len();
            let row = r
                .iter()
                .find(|x| x.name == e.name)
                .unwrap_or_else(|| panic!("row {} missing", e.id));
            assert!(!row.enabled, "{} saved disabled without spawning", e.id);
        }
        assert_eq!(
            saved_all, 15,
            "all 15 catalog servers saved as distinct rows"
        );
        assert_eq!(MCP_CATALOG.len(), 15);

        // With zero enabled saves above, no MCP server reached Connected and no tools snapshot exists.
        let snap = store.mcp_manager().connected_tools_snapshot().await;
        assert!(
            snap.is_empty(),
            "storage-only disabled saves must never connect/spawn any server"
        );
        let _ = store.shutdown().await;
    });
}

#[test]
fn market_mcp_loaded_server_enable_disable_toggle_closes_session_and_keeps_secret() {
    let _global_shutdown_guard =
        futures::executor::block_on(crate::b6_support::global_shutdown_test_serial().lock());
    futures::executor::block_on(async {
        use crate::mcp_manager_fixtures::{first_pid, log_text, pid_gone, PyDir};
        let py = PyDir::new();
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("storage: {e}"));
        let mut draft = py.draft_stdio("healthy_modern", false);
        draft.name = "toggle-e2e-srv".to_string();
        draft
            .env
            .insert("API_TOKEN".to_string(), "raw-secret-keep-1".to_string());
        let created = storage
            .mcp_servers()
            .create(draft)
            .await
            .unwrap_or_else(|e| panic!("create: {e}"));
        let id = created.id.clone();

        let services = StorageServices {
            chats: storage.chats(),
            skills: storage.skills(),
            engines: storage.engines(),
            model_settings: storage.model_settings(),
            settings: storage.settings(),
            mcp_servers: storage.mcp_servers(),
            cloud_providers: storage.cloud_providers(),
        };
        let root = py.dir.join("engines");
        let store = StorageStore::new(
            services,
            root,
            Vec::new(),
            Arc::new(NoopEngine),
            EngineId::new("fake"),
            "fake".to_string(),
            tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
        );

        // Initially disabled -> 0 live sessions and not offered to chat.
        assert!(store
            .mcp_manager()
            .connected_tools_snapshot()
            .await
            .is_empty());

        // ACTIVATE loaded server via toggle.
        let rows_on = store
            .mcp_set_enabled(id.clone(), true)
            .await
            .unwrap_or_else(|e| panic!("enable: {e}"));
        let r_on = rows_on
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("row on"));
        assert!(r_on.enabled, "row enabled after activation");
        assert_eq!(
            r_on.status_label, "Connected",
            "status Connected after enable healthcheck"
        );
        let snap_on = store.mcp_manager().connected_tools_snapshot().await;
        assert!(
            snap_on
                .iter()
                .any(|s| s.server_name == "toggle-e2e-srv" && !s.tools.is_empty()),
            "activated server tools offered in snapshot"
        );
        let log1 = log_text(&py.log);
        let pid = first_pid(&log1).unwrap_or_else(|| panic!("fixture pid logged"));

        // DEACTIVATE loaded server via toggle -> live session closed and PID reaped.
        let rows_off = store
            .mcp_set_enabled(id.clone(), false)
            .await
            .unwrap_or_else(|e| panic!("disable: {e}"));
        let r_off = rows_off
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("row off"));
        assert!(!r_off.enabled, "row disabled after deactivation");
        assert_eq!(
            r_off.status_label, "Disabled",
            "status Disabled after disable"
        );
        assert!(
            store
                .mcp_manager()
                .connected_tools_snapshot()
                .await
                .is_empty(),
            "deactivated server never offered to chat"
        );

        let mut reaped = pid_gone(pid);
        for _ in 0..80 {
            if reaped {
                break;
            }
            std::thread::park_timeout(std::time::Duration::from_millis(25));
            reaped = pid_gone(pid);
        }
        assert!(reaped, "fixture process {pid} must be reaped after disable");

        // Stored secret env value survived toggle round-trip unmasked in DB.
        let rec = storage
            .mcp_servers()
            .get_record(&id)
            .await
            .unwrap_or_else(|e| panic!("rec: {e}"))
            .unwrap_or_else(|| panic!("record present"));
        assert!(!rec.enabled);
        assert_eq!(
            rec.env.get("API_TOKEN").map(String::as_str),
            Some("raw-secret-keep-1")
        );

        let _ = store.shutdown().await;
    });
}

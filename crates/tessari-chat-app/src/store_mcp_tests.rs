use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use futures::stream::{self, BoxStream};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_storage::Storage;
use tessari_chat_types::{EngineId, McpTransport};
use tessari_chat_ui::mcp_state::{McpFormDraft, McpTestTarget};
use tessari_chat_ui::views::ChatStore;

use crate::mcp_manager_fixtures::{event_count, first_pid, log_text, pid_gone, PyDir};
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

async fn make_store() -> (StorageStore, Storage, PathBuf) {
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
    let root =
        std::env::temp_dir().join(format!("tessari-mcp-store-test-{}-{n}", std::process::id()));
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
    (store, storage, root)
}

fn stdio_form(name: &str, cmd: &str) -> McpFormDraft {
    McpFormDraft {
        name: name.to_string(),
        command: cmd.to_string(),
        args_text: String::new(),
        ..Default::default()
    }
}

#[test]
fn mcp_store_bridge_crud_masks_and_preserves_secrets_and_atomic_json_import() {
    futures::executor::block_on(async {
        let (store, storage, root) = make_store().await;
        let mut form = stdio_form("local-a", "/usr/bin/python3");
        form.env_text = "API_KEY=super-secret-env-999\nREGION=eu\n".to_string();
        form.headers_text = "X-Auth: header-secret-888\n".to_string();
        let rows = store
            .mcp_save(form)
            .await
            .unwrap_or_else(|e| panic!("create failed: {e}"));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].env.values().all(|v| v == "****"));
        assert_eq!(rows[0].status_label, "Disabled");

        // Edit non-secret timeout without touching secret fields -> raw secret preserved in DB.
        let id = rows[0].id.clone();
        let mut edit = stdio_form("local-a", "/usr/bin/python3");
        edit.editing_id = Some(id.clone());
        edit.env_text = "API_KEY=\nREGION=\n".to_string();
        edit.headers_text = "X-Auth: \n".to_string();
        edit.timeout_ms = "45000".to_string();
        let edited = store
            .mcp_save(edit)
            .await
            .unwrap_or_else(|e| panic!("edit failed: {e}"));
        assert_eq!(edited[0].timeout_ms, Some(45000));
        let rec = storage
            .mcp_servers()
            .get_record(&id)
            .await
            .unwrap_or_else(|e| panic!("get_record: {e}"))
            .unwrap_or_else(|| panic!("record missing"));
        assert_eq!(
            rec.env.get("API_KEY").map(String::as_str),
            Some("super-secret-env-999"),
            "editing non-secret fields must preserve stored secret, never write ****"
        );
        assert_eq!(
            rec.headers.get("X-Auth").map(String::as_str),
            Some("header-secret-888")
        );

        // Invalid JSON import leaves DB list unchanged and never echoes secret query token.
        let bad_import = "{\"mcpServers\":{\"foo\":{\"type\":\"http\",\"url\":\"https://mcp.example.com/mcp?token=top-secret-query-val bad\"}}}";
        let err = store
            .mcp_import_json(bad_import.to_string())
            .await
            .expect_err("malformed URL JSON import must fail");
        assert!(
            !err.contains("top-secret-query-val"),
            "import error leaked token: {err}"
        );
        assert_eq!(
            storage.mcp_servers().list().await.unwrap_or_default().len(),
            1,
            "failed import must not touch stored configs"
        );

        // Valid import adds new server and preserves unrelated existing server.
        let ok_import = "{\"mcpServers\":{\"imported-b\":{\"command\":\"/bin/echo\"}}}";
        let after_import = store
            .mcp_import_json(ok_import.to_string())
            .await
            .unwrap_or_else(|e| panic!("valid import failed: {e}"));
        assert_eq!(after_import.len(), 2);

        // Invalid manual form line refuses without echoing typed secret value.
        let mut bad_form = stdio_form("bad-line", "/bin/echo");
        bad_form.env_text = "NOEQUALS_SECRET_XYZ".to_string();
        let ferr = store
            .mcp_save(bad_form)
            .await
            .expect_err("bad env line refused");
        assert!(
            !ferr.contains("NOEQUALS_SECRET_XYZ"),
            "form error leaked secret: {ferr}"
        );

        // Delete removes row from DB and list.
        let after_del = store
            .mcp_delete(id.clone())
            .await
            .unwrap_or_else(|e| panic!("delete failed: {e}"));
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].name, "imported-b");
        let _ = std::fs::remove_dir_all(&root);
    });
}

#[test]
fn mcp_store_bridge_save_never_spawns_child_healthcheck_and_shutdown_reaps_group() {
    let _serial =
        futures::executor::block_on(crate::b6_support::global_shutdown_test_serial().lock());
    futures::executor::block_on(async {
        let (store, storage, root) = make_store().await;
        let fx = PyDir::new();
        let py_draft = fx.draft_stdio("healthy_modern", false);
        let mut form = stdio_form(
            &py_draft.name,
            &py_draft.command.clone().unwrap_or_default(),
        );
        form.args_text = py_draft.args.join("\n");
        // Import via mcp_save preserves args one per line and enabled=false.
        form.env_text = "SECRET_ENV=env-secret-555".to_string();
        let rows = store
            .mcp_save(form)
            .await
            .unwrap_or_else(|e| panic!("create py server failed: {e}"));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            event_count(&log_text(&fx.log), "start"),
            0,
            "saving a server must NEVER spawn its stdio child"
        );

        let id = rows[0].id.clone();
        let rec = storage
            .mcp_servers()
            .get_record(&id)
            .await
            .unwrap_or_else(|e| panic!("record: {e}"))
            .unwrap_or_else(|| panic!("missing"));
        assert_eq!(rec.transport, McpTransport::Stdio);
        assert_eq!(
            rec.env.get("SECRET_ENV").map(String::as_str),
            Some("env-secret-555")
        );

        // Explicit healthcheck on disabled-by-DB server via Name must NOT flip enabled.
        let before_disable = store.mcp_list().await.unwrap_or_default();
        assert_eq!(before_disable[0].status_label, "Disabled");
        let dis_test = store
            .mcp_test(McpTestTarget::Name(py_draft.name.clone()))
            .await
            .unwrap_or_else(|e| panic!("test by name failed: {e}"));
        assert!(
            dis_test
                .notice
                .starts_with(&format!("MCP test {}: Connected", py_draft.name)),
            "disabled server test should connect and report: {}",
            dis_test.notice
        );
        let rec_after = storage
            .mcp_servers()
            .get_record(&id)
            .await
            .unwrap_or_else(|e| panic!("record: {e}"))
            .unwrap_or_else(|| panic!("missing"));
        assert!(
            !rec_after.enabled,
            "healthchecking a disabled server must not flip DB enabled flag"
        );
        // Close live session via disable (reaps group) before shutdown check.
        let off_rows = store
            .mcp_set_enabled(id.clone(), false)
            .await
            .unwrap_or_else(|e| panic!("set_enabled false failed: {e}"));
        assert_eq!(off_rows[0].status_label, "Disabled");

        // Enable via bridge connects; then store.shutdown() must reap live child process group.
        let _on = store
            .mcp_set_enabled(id.clone(), true)
            .await
            .unwrap_or_else(|e| panic!("set_enabled true failed: {e}"));
        let log = log_text(&fx.log);
        let pid = first_pid(&log).unwrap_or(0);
        assert!(pid > 0, "stdio child must have started when enabled");

        store
            .shutdown()
            .await
            .unwrap_or_else(|e| panic!("store shutdown failed: {e}"));
        let reaped = pid_gone(pid);
        if !reaped {
            let _ = store.mcp_set_enabled(id.clone(), false).await;
        }
        assert!(
            reaped,
            "store.shutdown() must close MCP sessions and reap child group"
        );
        let _ = std::fs::remove_dir_all(&root);
    });
}

#[test]
fn mcp_store_bridge_oauth_on_stdio_refuses_without_invoking_browser_opener() {
    futures::executor::block_on(async {
        let (store, _storage, root) = make_store().await;
        let opener_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter_clone = opener_calls.clone();
        let store = store.with_mcp_oauth_opener(move |_url| {
            counter_clone.fetch_add(1, Ordering::SeqCst);
        });
        let mut form = stdio_form("stdio-oauth-refusal", "/bin/echo");
        form.auth_mode = tessari_chat_types::McpAuthMode::OAuth;
        let rows = store
            .mcp_save(form)
            .await
            .unwrap_or_else(|e| panic!("save failed: {e}"));
        assert_eq!(rows.len(), 1);
        let id = rows[0].id.clone();
        let err = store
            .mcp_sign_in_oauth(id)
            .await
            .expect_err("OAuth sign-in for non-HTTP URL must fail");
        assert!(!err.is_empty());
        assert!(!err.contains("secret"));
        assert_eq!(
            opener_calls.load(Ordering::SeqCst),
            0,
            "refused OAuth flow must never invoke browser opener"
        );
        let _ = std::fs::remove_dir_all(&root);
    });
}

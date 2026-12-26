//! Shared fixtures and store builder for W4 plugin component tests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, BoxStream};
use serde_json::json;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_infrastructure::mcp::stdio::StdioTimeouts;
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;

use crate::mcp_manager::McpManager;
use crate::store::{StorageServices, StorageStore};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

pub(crate) struct TestDir(pub(crate) PathBuf);

impl TestDir {
    pub(crate) fn new(tag: &str) -> Self {
        let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("tessari-pg3-app-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap_or_else(|e| panic!("mkdir fixture: {e}"));
        Self(p)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

pub(crate) fn fast_timeouts() -> StdioTimeouts {
    StdioTimeouts {
        probe: Duration::from_millis(500),
        init: Duration::from_millis(1_500),
        list: Duration::from_millis(800),
        call: Duration::from_secs(2),
        close_grace: Duration::from_millis(120),
    }
}

pub(crate) fn write_file(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("mkdir parent: {e}"));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

fn write_json(path: &Path, value: &serde_json::Value) {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|e| panic!("json: {e}"));
    write_file(path, &text);
}

pub(crate) fn make_full_plugin(dir: &Path, with_mcp: Option<(&str, Vec<String>)>) {
    write_json(
        &dir.join(".claude-plugin/plugin.json"),
        &json!({"name": "pack", "version": "1.0.0", "description": "pack plugin"}),
    );
    write_file(
        &dir.join("skills/alpha/SKILL.md"),
        "---\nname: alpha\ndescription: Alpha from pack\n---\nPACK ALPHA BODY\n",
    );
    write_file(
        &dir.join("commands/deploy.md"),
        "---\ndescription: Deploy app\nargument-hint: <target>\n---\nDeploy $ARGUMENTS[0]/$ARGUMENTS[1] second=$1 from ${CLAUDE_PLUGIN_ROOT}",
    );
    write_json(
        &dir.join("hooks/tessari-hooks.json"),
        &json!({
            "version": 1,
            "hooks": [
                {"id": "r1", "event": "PreToolUse", "when": {"type": "text_matches", "field": "prompt", "pattern": "x", "mode": "contains"}, "then": [{"type": "inject_context", "text": "note"}]}
            ]
        }),
    );
    write_json(
        &dir.join("hooks/hooks.json"),
        &json!({
            "hooks": {
                "PreToolUse": [{"matcher": "bash", "hooks": [{"type": "command", "command": "echo hi"}]}]
            }
        }),
    );
    if let Some((cmd, args)) = with_mcp {
        write_json(
            &dir.join(".mcp.json"),
            &json!({"mcpServers": {"srv": {"command": cmd, "args": args}}}),
        );
    }
}

pub(crate) fn make_store(root: &Path, storage: &Storage) -> StorageStore {
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    StorageStore::new(
        services,
        root.join("engines"),
        Vec::new(),
        Arc::new(NoopEngine),
        EngineId::new("fake"),
        "fake".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
    .with_plugins_service(storage.plugins())
    .with_plugins_root(root.join("plugins-home"))
    .with_mcp_manager(McpManager::new(storage.mcp_servers()).with_timeouts(fast_timeouts()))
}

pub(crate) async fn open_disk_retry(dir: &Path) -> Storage {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    loop {
        tick.tick().await;
        match Storage::open_tessarikv(dir).await {
            Ok(s) => return s,
            Err(e) => {
                assert!(e.to_string().contains("locked"), "non-lock open error: {e}");
                assert!(tokio::time::Instant::now() < deadline, "reopen timeout");
            }
        }
    }
}

//! `SH4` real `StorageStore` `ChatStore` SSH bridge tests (temp fixture config, fake transport).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::stream::{self, BoxStream};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_infrastructure::models_discovery::ModelDiscovery;
use tessari_chat_infrastructure::ssh_transport::{SshTransport, SshTransportError};
use tessari_chat_storage::Storage;
use tessari_chat_types::{EngineId, SshHost, SshHostDraft};
use tessari_chat_ui::views::ChatStore;

use crate::store::{StorageServices, StorageStore};

struct IdleEngine;

impl Engine for IdleEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        Box::pin(stream::empty())
    }
}

struct FakeTransport {
    calls: Mutex<Vec<(String, String, String)>>,
}

impl FakeTransport {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl SshTransport for FakeTransport {
    async fn run_ssh_command(
        &self,
        target: &SshHost,
        remote_dir: &str,
        remote_command: &str,
    ) -> Result<String, SshTransportError> {
        self.calls
            .lock()
            .map_err(|_| SshTransportError::CommandFailed {
                detail: "lock".to_string(),
            })?
            .push((
                target.hostname.clone(),
                remote_dir.to_string(),
                remote_command.to_string(),
            ));
        if remote_command == "ls -1" {
            Ok("src\ndocs\n".to_string())
        } else {
            Ok(String::new())
        }
    }
}

fn read_cfg(p: &Path) -> Vec<u8> {
    fs::read(p).unwrap_or_default()
}

async fn make_store(
    base: &Path,
    cfg_path: PathBuf,
    fake: Arc<FakeTransport>,
) -> (Storage, StorageStore) {
    let storage = Storage::open_tessarikv(&base.join("db"))
        .await
        .unwrap_or_else(|e| panic!("open storage: {e}"));
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let tr: Arc<dyn SshTransport> = fake;
    let store = StorageStore::new(
        services,
        base.join("engines"),
        vec![("installed", base.join("skills"))],
        Arc::new(IdleEngine),
        EngineId::new("sh4-bridge"),
        "sh4-bridge".to_string(),
        ModelDiscovery::default(),
    )
    .with_ssh_hosts(storage.ssh_hosts())
    .with_ssh_transport(tr)
    .with_ssh_config_path(cfg_path);
    (storage, store)
}

#[tokio::test]
async fn sh4_storage_store_ssh_bridge_preview_import_manual_delete_probe_and_list() {
    let base = std::env::temp_dir().join(format!("tessari-sh4-bridge-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let cfg = base.join("ssh_config");
    fs::write(
        &cfg,
        "Host cfgbox\n  HostName 10.0.0.50\n  Port 2222\n  User bob\n",
    )
    .unwrap_or_else(|e| panic!("write cfg: {e}"));
    let before_sha = read_cfg(&cfg);

    let fake = Arc::new(FakeTransport::new());
    let (storage, store) = make_store(&base, cfg.clone(), fake.clone()).await;

    let preview = store
        .preview_ssh_config_hosts()
        .await
        .unwrap_or_else(|e| panic!("preview failed: {e}"));
    assert_eq!(preview.len(), 1, "preview parses fixture config candidates");
    assert_eq!(preview[0].alias, "cfgbox");
    assert_eq!(preview[0].username, "bob");

    let imported = store
        .import_ssh_config_candidate(preview[0].clone())
        .await
        .unwrap_or_else(|e| panic!("import failed: {e}"));
    assert!(imported.added_from_config);
    assert!(
        store
            .import_ssh_config_candidate(preview[0].clone())
            .await
            .is_err(),
        "duplicate import refused"
    );

    let manual = store
        .add_ssh_host_manual(SshHostDraft {
            name: "manual-ssh".to_string(),
            hostname: "10.0.0.77".to_string(),
            port: 22,
            username: "dev".to_string(),
            identity_file: None,
            added_from_config: false,
        })
        .await
        .unwrap_or_else(|e| panic!("manual add failed: {e}"));
    assert!(!manual.added_from_config);
    assert_eq!(store.list_ssh_hosts().await.unwrap_or_default().len(), 2);

    let bad = store
        .add_ssh_host_manual(SshHostDraft {
            name: "x".to_string(),
            hostname: "-oProxyCommand=id".to_string(),
            port: 22,
            username: String::new(),
            identity_file: None,
            added_from_config: false,
        })
        .await;
    assert!(bad.is_err(), "bridge refuses hostile hostname draft");

    tokio::time::timeout(
        Duration::from_secs(5),
        store.test_ssh_host_connection(imported.id.clone()),
    )
    .await
    .unwrap_or_else(|_| panic!("test connection bridge timed out"))
    .unwrap_or_else(|e| panic!("test connection failed: {e}"));

    let entries = tokio::time::timeout(
        Duration::from_secs(5),
        store.list_remote_folder_entries(imported.id.clone(), "/srv".to_string()),
    )
    .await
    .unwrap_or_else(|_| panic!("list remote folder bridge timed out"))
    .unwrap_or_else(|e| panic!("list remote folder failed: {e}"));
    assert_eq!(entries, vec!["src".to_string(), "docs".to_string()]);

    store
        .delete_ssh_host(manual.id.clone())
        .await
        .unwrap_or_else(|e| panic!("delete failed: {e}"));
    assert_eq!(
        storage.ssh_hosts().list().await.unwrap_or_default().len(),
        1
    );
    assert_eq!(
        read_cfg(&cfg),
        before_sha,
        "ssh config fixture sha256 unchanged"
    );

    drop(store);
    drop(storage);
    let _ = fs::remove_dir_all(&base);
}

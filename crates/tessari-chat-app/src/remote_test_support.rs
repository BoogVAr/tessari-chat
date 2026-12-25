//! Shared helpers for `SH3` remote routing tests (temp dirs, fakes, fixture builder).

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures::stream::{self, BoxStream};
use futures::StreamExt;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_infrastructure::ssh_transport::{SshTransport, SshTransportError};
use tessari_chat_infrastructure::tools::tool_specs;
use tessari_chat_storage::Storage;
use tessari_chat_types::{ChatId, EngineId, RemoteTarget, SshHost, SshHostDraft};
use tessari_chat_ui::views::ChatStore;
use tessari_chat_ui::ComposerMode;

use super::store::{StorageServices, StorageStore};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

pub(super) struct TempDir(pub(super) PathBuf);

impl TempDir {
    pub(super) fn new(tag: &str) -> Self {
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "tessari-sh3-app-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap_or_else(|e| panic!("temp mkdir failed: {e}"));
        Self(fs::canonicalize(&p).unwrap_or_else(|e| panic!("canonicalize: {e}")))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub(super) struct FakeSshTransport {
    calls: Mutex<Vec<(String, String, String)>>,
    queue: Mutex<VecDeque<std::result::Result<String, SshTransportError>>>,
}

impl FakeSshTransport {
    pub(super) fn with_results(
        items: Vec<std::result::Result<String, SshTransportError>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            queue: Mutex::new(items.into()),
        })
    }

    pub(super) fn call_count(&self) -> usize {
        self.calls.lock().map(|c| c.len()).unwrap_or_default()
    }

    pub(super) fn first_call(&self) -> (String, String, String) {
        self.calls
            .lock()
            .ok()
            .and_then(|c| c.first().cloned())
            .unwrap_or_default()
    }
}

pub(super) fn fake_arc(fake: &Arc<FakeSshTransport>) -> Arc<dyn SshTransport> {
    let tr: Arc<dyn SshTransport> = fake.clone();
    tr
}

#[async_trait::async_trait]
impl SshTransport for FakeSshTransport {
    async fn run_ssh_command(
        &self,
        target: &SshHost,
        remote_dir: &str,
        remote_command: &str,
    ) -> std::result::Result<String, SshTransportError> {
        if let Ok(mut c) = self.calls.lock() {
            c.push((
                target.ssh_destination(),
                remote_dir.to_string(),
                remote_command.to_string(),
            ));
        }
        self.queue
            .lock()
            .ok()
            .and_then(|mut q| q.pop_front())
            .unwrap_or_else(|| Ok("default-remote-ok\n".to_string()))
    }
}

pub(super) struct ScriptedToolEngine {
    pub(super) scripts: Vec<Vec<EngineEvent>>,
    pub(super) next_call: AtomicUsize,
}

impl Engine for ScriptedToolEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        let idx = self.next_call.fetch_add(1, Ordering::SeqCst);
        let events = self
            .scripts
            .get(idx)
            .cloned()
            .unwrap_or_else(|| text_turn("fallback-done"));
        Box::pin(stream::iter(events.into_iter().map(Ok)))
    }
}

pub(super) fn tool_call_event(call_no: usize, name: &str, args: &str) -> EngineEvent {
    EngineEvent::ToolCall {
        id: format!("call-{call_no}-{name}"),
        name: name.to_string(),
        arguments: args.to_string(),
    }
}

pub(super) fn one_tool_turn(call_no: usize, name: &str, args: &str) -> Vec<EngineEvent> {
    vec![tool_call_event(call_no, name, args), EngineEvent::Done]
}

pub(super) fn text_turn(text: &str) -> Vec<EngineEvent> {
    vec![
        EngineEvent::Token {
            delta: text.to_string(),
        },
        EngineEvent::Done,
    ]
}

pub(super) async fn make_local_chat(store: &StorageStore, dir: &Path) -> ChatId {
    let chat = store
        .create_chat(None)
        .await
        .unwrap_or_else(|e| panic!("create: {e}"));
    store
        .set_chat_working_dir(chat.id(), dir.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("set wd: {e}"));
    chat.id()
}

fn services_for(storage: &Storage) -> StorageServices {
    StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    }
}

pub(super) fn plain_store(
    storage: &Storage,
    base: &Path,
    engine: Arc<dyn Engine>,
    fake: &Arc<FakeSshTransport>,
) -> StorageStore {
    StorageStore::new(
        services_for(storage),
        base.join("engines"),
        vec![("installed", base.join("skills"))],
        engine,
        EngineId::new("sh3-scripted"),
        "sh3-scripted".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
    .with_ssh_transport(fake_arc(fake))
}

pub(super) struct RemoteFixture {
    pub(super) _tmp: TempDir,
    pub(super) local_dir: PathBuf,
    pub(super) storage: Storage,
    pub(super) store: StorageStore,
    pub(super) cid: ChatId,
    pub(super) fake: Arc<FakeSshTransport>,
}

pub(super) async fn remote_fixture(
    tag: &str,
    scripts: Vec<Vec<EngineEvent>>,
    fake: Arc<FakeSshTransport>,
) -> RemoteFixture {
    let tmp = TempDir::new(tag);
    let local_dir = tmp.0.join("local-project");
    fs::create_dir_all(&local_dir).unwrap_or_default();
    fs::write(local_dir.join("keep.txt"), b"keep\n").unwrap_or_default();
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage: {e}"));
    let host = storage
        .ssh_hosts()
        .add_host(SshHostDraft {
            name: "devbox".to_string(),
            hostname: "10.9.9.9".to_string(),
            port: 22,
            username: "bob".to_string(),
            identity_file: None,
            added_from_config: false,
        })
        .await
        .unwrap_or_else(|e| panic!("seed host: {e}"));
    let store = StorageStore::new(
        services_for(&storage),
        tmp.0.join("engines"),
        vec![("installed", tmp.0.join("skills"))],
        Arc::new(ScriptedToolEngine {
            scripts,
            next_call: AtomicUsize::new(0),
        }),
        EngineId::new("sh3-scripted"),
        "sh3-scripted".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
    .with_ssh_hosts(storage.ssh_hosts())
    .with_ssh_transport(fake_arc(&fake));
    let cid = make_local_chat(&store, &local_dir).await;
    let target = RemoteTarget::new(&host.id, "/srv/app").unwrap_or_else(|e| panic!("rt: {e}"));
    store
        .set_chat_remote_target(cid, Some(target))
        .await
        .unwrap_or_else(|e| panic!("bind remote: {e}"));
    RemoteFixture {
        _tmp: tmp,
        local_dir,
        storage,
        store,
        cid,
        fake,
    }
}

pub(super) async fn run_turn(store: &StorageStore, cid: ChatId, prompt: &str) -> Vec<String> {
    let mut s = Box::pin(store.stream_reply(
        cid,
        prompt.to_string(),
        Vec::new(),
        ComposerMode::Auto,
        Default::default(),
        None,
    ));
    let mut errs = Vec::new();
    let drained = tokio::time::timeout(std::time::Duration::from_secs(25), async {
        while let Some(ev) = s.next().await {
            if let Err(e) = ev {
                errs.push(e);
            }
        }
    })
    .await;
    assert!(drained.is_ok(), "stream_reply timed out");
    errs
}

pub(super) fn snapshot_dir_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    if let Ok(rd) = fs::read_dir(root) {
        for entry in rd.flatten() {
            if entry.metadata().map(|m| m.is_file()).unwrap_or(false) {
                out.insert(
                    entry.file_name().to_string_lossy().into_owned(),
                    fs::read(entry.path()).unwrap_or_default(),
                );
            }
        }
    }
    out
}

pub(super) fn non_bash_tool_names() -> Vec<String> {
    tool_specs()
        .into_iter()
        .map(|s| s.name)
        .filter(|n| n != "bash")
        .collect()
}

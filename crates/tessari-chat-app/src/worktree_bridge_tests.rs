//! Real `StorageStore` worktree bridge integration tests (`WT4`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use futures::stream::{self, BoxStream};
use tessari_chat_core::chats::ExecutionStrategy;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_storage::Storage;
use tessari_chat_types::{ChatId, EngineId};
use tessari_chat_ui::views::ChatStore;

use crate::store::{StorageServices, StorageStore};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempGuard(PathBuf);

impl TempGuard {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "tessari-wt4-bridge-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap_or_else(|e| panic!("temp mkdir: {e}"));
        let c = fs::canonicalize(&p).unwrap_or_else(|e| panic!("temp canonicalize: {e}"));
        Self(c)
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct IdleEngine;

impl Engine for IdleEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        Box::pin(stream::empty())
    }
}

fn git_capture(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap_or_else(|e| panic!("git spawn: {e}"));
    assert!(out.status.success(), "git {args:?} failed");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_git_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap_or_else(|e| panic!("mkdir repo: {e}"));
    git_capture(repo, &["init"]);
    fs::write(repo.join("seed.txt"), "seed\n").unwrap_or_else(|e| panic!("write seed: {e}"));
    git_capture(repo, &["add", "seed.txt"]);
    git_capture(
        repo,
        &[
            "-c",
            "user.name=WT4 Fixture",
            "-c",
            "user.email=wt4@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "init",
        ],
    );
}

fn build_store(storage: &Storage, base: &Path) -> StorageStore {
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
        base.join("engines"),
        vec![("installed", base.join("skills"))],
        Arc::new(IdleEngine),
        EngineId::new("wt4-idle"),
        "wt4-idle".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
}

async fn chat_in_dir(store: &StorageStore, dir: &Path) -> ChatId {
    let chat = store
        .create_chat(None)
        .await
        .unwrap_or_else(|e| panic!("create_chat: {e}"));
    store
        .set_chat_working_dir(chat.id(), dir.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("set_chat_working_dir: {e}"));
    chat.id()
}

#[test]
fn wt4_storage_store_git_bridge_inspects_ensures_and_persists_worktree() {
    crate::runtime::tokio_runtime().block_on(async {
        let tmp = TempGuard::new("git");
        let repo = tmp.0.join("repo");
        init_git_repo(&repo);
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("storage: {e}"));
        let store = build_store(&storage, &tmp.0.join("app"));
        let cid = chat_in_dir(&store, &repo).await;

        assert!(store.inspect_chat_git_worktree(cid).await == Ok(true));
        let updated = store
            .ensure_chat_worktree(cid)
            .await
            .unwrap_or_else(|e| panic!("ensure failed: {e}"));
        assert_eq!(updated.execution_strategy(), ExecutionStrategy::Worktree);
        let wt_path = updated.worktree_dir().unwrap_or_default().to_string();
        assert!(!wt_path.is_empty() && Path::new(&wt_path).is_dir());
        assert!(!Path::new(&wt_path).starts_with(&repo));

        let reloaded = storage
            .chats()
            .get_chat(cid)
            .await
            .unwrap_or_else(|e| panic!("get_chat: {e}"));
        assert_eq!(reloaded.execution_strategy(), ExecutionStrategy::Worktree);
        assert_eq!(reloaded.worktree_dir(), Some(wt_path.as_str()));

        let again = store
            .ensure_chat_worktree(cid)
            .await
            .unwrap_or_else(|e| panic!("idempotent ensure: {e}"));
        assert_eq!(again.worktree_dir(), Some(wt_path.as_str()));

        let local = store
            .set_chat_worktree_binding(cid, ExecutionStrategy::Local, None)
            .await
            .unwrap_or_else(|e| panic!("switch local: {e}"));
        assert_eq!(local.execution_strategy(), ExecutionStrategy::Local);
        assert!(Path::new(&wt_path).is_dir(), "worktree never auto-deleted");
    });
}

#[test]
fn wt4_storage_store_git_bridge_non_git_refuses_and_keeps_local() {
    crate::runtime::tokio_runtime().block_on(async {
        let tmp = TempGuard::new("nongit");
        let plain = tmp.0.join("plain");
        fs::create_dir_all(&plain).unwrap_or_else(|e| panic!("mkdir plain: {e}"));
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("storage: {e}"));
        let store = build_store(&storage, &tmp.0.join("app"));
        let cid = chat_in_dir(&store, &plain).await;

        assert!(store.inspect_chat_git_worktree(cid).await == Ok(false));
        let err = store
            .ensure_chat_worktree(cid)
            .await
            .err()
            .unwrap_or_default();
        assert!(!err.is_empty());
        let chat = storage
            .chats()
            .get_chat(cid)
            .await
            .unwrap_or_else(|e| panic!("get_chat: {e}"));
        assert_eq!(chat.execution_strategy(), ExecutionStrategy::Local);
        assert_eq!(chat.worktree_dir(), None);
    });
}

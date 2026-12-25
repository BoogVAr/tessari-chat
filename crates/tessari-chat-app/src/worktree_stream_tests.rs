//! `WT3` birth-site routing and tool isolation tests on real `StorageStore::stream_reply`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use futures::stream::{self, BoxStream};
use futures::StreamExt;
use tessari_chat_core::chats::ExecutionStrategy;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_infrastructure::git_worktree::GitWorktreeService;
use tessari_chat_storage::Storage;
use tessari_chat_types::{ChatId, EngineId};
use tessari_chat_ui::views::{ChatStore, StreamEvent};
use tessari_chat_ui::ComposerMode;

use crate::store::{StorageServices, StorageStore};
use crate::worktree_turn::{
    persists_tool_cd_to_project, plan_turn_working_dir, WORKTREE_UNAVAILABLE_NOTICE,
};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempGuard(PathBuf);

impl TempGuard {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("tessari-wt3-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap_or_else(|e| panic!("temp mkdir failed: {e}"));
        let c = fs::canonicalize(&p).unwrap_or_else(|e| panic!("temp canonicalize failed: {e}"));
        Self(c)
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn real_git() -> PathBuf {
    let path_env = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_env) {
        let cand = dir.join("git");
        if cand.is_file() {
            return cand;
        }
    }
    PathBuf::from("git")
}

fn git_capture(repo: &Path, args: &[&str]) -> String {
    let out = Command::new(real_git())
        .current_dir(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap_or_else(|e| panic!("git spawn failed: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_fixture_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap_or_else(|e| panic!("mkdir repo failed: {e}"));
    git_capture(repo, &["init"]);
    fs::write(repo.join("file.txt"), "baseline\n").unwrap_or_else(|e| panic!("write fixture: {e}"));
    git_capture(repo, &["add", "file.txt"]);
    git_capture(
        repo,
        &[
            "-c",
            "user.name=WT3 Fixture",
            "-c",
            "user.email=wt3-fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "init",
        ],
    );
}

struct ScriptedToolEngine {
    scripts: Vec<Vec<EngineEvent>>,
    next_call: AtomicUsize,
}

impl ScriptedToolEngine {
    fn new(scripts: Vec<Vec<EngineEvent>>) -> Arc<Self> {
        Arc::new(Self {
            scripts,
            next_call: AtomicUsize::new(0),
        })
    }

    fn call_count(&self) -> usize {
        self.next_call.load(Ordering::SeqCst)
    }
}

impl Engine for ScriptedToolEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        let idx = self.next_call.fetch_add(1, Ordering::SeqCst);
        let events = self.scripts.get(idx).cloned().unwrap_or_else(|| {
            vec![
                EngineEvent::Token {
                    delta: "done".to_string(),
                },
                EngineEvent::Done,
            ]
        });
        Box::pin(stream::iter(events.into_iter().map(Ok)))
    }
}

fn tool_turn(call_no: usize, name: &str, args: &str) -> Vec<EngineEvent> {
    vec![
        EngineEvent::ToolCall {
            id: format!("call-{call_no}"),
            name: name.to_string(),
            arguments: args.to_string(),
        },
        EngineEvent::Done,
    ]
}

fn text_turn(text: &str) -> Vec<EngineEvent> {
    vec![
        EngineEvent::Token {
            delta: text.to_string(),
        },
        EngineEvent::Done,
    ]
}

fn build_store(storage: &Storage, base: &Path, engine: Arc<dyn Engine>) -> StorageStore {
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
        engine,
        EngineId::new("wt3-scripted"),
        "wt3-scripted".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
}

async fn drain_stream(
    mut s: BoxStream<'static, std::result::Result<StreamEvent, String>>,
) -> (Vec<String>, usize) {
    let mut errs = Vec::new();
    let mut count = 0usize;
    while let Some(ev) = s.next().await {
        count = count.saturating_add(1);
        if let Err(e) = ev {
            errs.push(e);
        }
    }
    (errs, count)
}

async fn run_turn(store: &StorageStore, cid: ChatId, prompt: &str) -> (Vec<String>, usize) {
    let s = store.stream_reply(
        cid,
        prompt.to_string(),
        Vec::new(),
        ComposerMode::Auto,
        Default::default(),
        None,
    );
    tokio::time::timeout(std::time::Duration::from_secs(20), drain_stream(s))
        .await
        .unwrap_or_else(|_| panic!("turn stream timed out"))
}

async fn make_chat_with_dir(store: &StorageStore, dir: &Path) -> ChatId {
    let chat = store
        .create_chat(None)
        .await
        .unwrap_or_else(|e| panic!("create_chat failed: {e}"));
    let cid = chat.id();
    store
        .set_chat_working_dir(cid, dir.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("set_chat_working_dir failed: {e}"));
    cid
}

#[test]
fn wt3_plan_turn_working_dir_pure_branches_and_cd_rule() {
    let def = Path::new("/default/work");
    let local_none = plan_turn_working_dir(None, ExecutionStrategy::Local, None, def, false)
        .unwrap_or_else(|e| panic!("Local default plan should succeed: {e}"));
    assert_eq!(local_none.effective_dir, "/default/work");
    assert!(local_none.persist_project_default);

    let local_set = plan_turn_working_dir(
        Some("/proj"),
        ExecutionStrategy::Local,
        Some("/wt"),
        def,
        true,
    )
    .unwrap_or_else(|e| panic!("Local set plan failed: {e}"));
    assert_eq!(local_set.effective_dir, "/proj");
    assert!(!local_set.persist_project_default);

    let wt_ok = plan_turn_working_dir(
        Some("/proj"),
        ExecutionStrategy::Worktree,
        Some("/wt/tree"),
        def,
        true,
    )
    .unwrap_or_else(|e| panic!("Worktree plan failed: {e}"));
    assert_eq!(wt_ok.effective_dir, "/wt/tree");
    assert!(!wt_ok.persist_project_default);

    assert!(plan_turn_working_dir(
        Some("/proj"),
        ExecutionStrategy::Worktree,
        Some("/wt/tree"),
        def,
        false
    )
    .is_err());
    assert!(
        plan_turn_working_dir(Some("/proj"), ExecutionStrategy::Worktree, None, def, true).is_err()
    );

    assert!(persists_tool_cd_to_project(ExecutionStrategy::Local));
    assert!(!persists_tool_cd_to_project(ExecutionStrategy::Worktree));
}

#[test]
fn wt3_worktree_turn_write_and_bash_pwd_stay_in_worktree_and_switch_local_keeps_both() {
    crate::runtime::tokio_runtime().block_on(async {
        let tmp = TempGuard::new("wt-turn");
        let main = tmp.0.join("repo");
        let wt_root = tmp.0.join("worktrees");
        init_fixture_repo(&main);
        let head_before = git_capture(&main, &["rev-parse", "HEAD"]);
        let branch_before = git_capture(&main, &["symbolic-ref", "--short", "HEAD"]);

        let cid_seed = ChatId::new();
        let svc = GitWorktreeService::new(wt_root);
        let wt_out = svc
            .ensure_worktree(cid_seed, &main)
            .await
            .unwrap_or_else(|e| panic!("ensure worktree failed: {e}"));
        let wt_dir = wt_out.dir;
        let wt_str = wt_dir.to_string_lossy().into_owned();

        let scripts = vec![
            tool_turn(
                1,
                "write",
                r#"{"file_path":"wt-only.txt","content":"written in worktree\n"}"#,
            ),
            text_turn("wrote wt"),
            tool_turn(
                2,
                "bash",
                r#"{"description":"Print worktree directory","command":"pwd"}"#,
            ),
            text_turn("printed pwd"),
            tool_turn(
                3,
                "write",
                r#"{"file_path":"local-only.txt","content":"written in main\n"}"#,
            ),
            text_turn("wrote local"),
            tool_turn(
                4,
                "bash",
                r#"{"description":"Print main directory","command":"pwd"}"#,
            ),
            text_turn("printed main pwd"),
        ];
        let engine = ScriptedToolEngine::new(scripts);
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("in_memory: {e}"));
        let store = build_store(&storage, &tmp.0.join("app"), engine.clone());
        let cid = make_chat_with_dir(&store, &main).await;

        store
            .set_chat_worktree_binding(cid, ExecutionStrategy::Worktree, Some(wt_str.clone()))
            .await
            .unwrap_or_else(|e| panic!("bind worktree strategy failed: {e}"));

        let (errs1, _) = run_turn(&store, cid, "write file in worktree").await;
        assert!(errs1.is_empty(), "turn 1 stream errors: {errs1:?}");
        assert!(
            wt_dir.join("wt-only.txt").is_file(),
            "file written inside worktree"
        );
        assert_eq!(
            fs::read_to_string(wt_dir.join("wt-only.txt")).unwrap_or_default(),
            "written in worktree\n"
        );
        assert!(
            !main.join("wt-only.txt").exists(),
            "0 worktree file leaked into main checkout"
        );
        assert_eq!(
            git_capture(&main, &["status", "--porcelain"]),
            "",
            "main status clean"
        );
        assert_eq!(
            git_capture(&main, &["rev-parse", "HEAD"]),
            head_before,
            "main HEAD unchanged"
        );

        let (errs2, _) = run_turn(&store, cid, "run bash pwd in worktree").await;
        assert!(errs2.is_empty(), "turn 2 errors: {errs2:?}");
        let chat_after_wt = storage
            .chats()
            .get_chat(cid)
            .await
            .unwrap_or_else(|e| panic!("get_chat: {e}"));
        let pwd_wt_hit = chat_after_wt
            .messages()
            .iter()
            .filter(|m| m.content().contains("[tool bash"))
            .any(|m| m.content().contains(&wt_str));
        assert!(
            pwd_wt_hit,
            "bash pwd in worktree turn reported worktree path {wt_str}"
        );
        assert_eq!(
            chat_after_wt.working_dir(),
            Some(main.to_string_lossy().as_ref()),
            "project working_dir unchanged after Worktree turns"
        );

        store
            .set_chat_worktree_binding(cid, ExecutionStrategy::Local, Some(wt_str.clone()))
            .await
            .unwrap_or_else(|e| panic!("switch Local failed: {e}"));
        let (errs3, _) = run_turn(&store, cid, "write local file").await;
        assert!(errs3.is_empty(), "turn 3 errors: {errs3:?}");
        assert!(
            main.join("local-only.txt").is_file(),
            "Local turn wrote into project dir"
        );
        assert!(
            !wt_dir.join("local-only.txt").exists(),
            "Local turn did not write into worktree"
        );
        assert!(
            wt_dir.join("wt-only.txt").is_file(),
            "prior worktree file preserved on disk"
        );
        assert_eq!(git_capture(&main, &["rev-parse", "HEAD"]), head_before);
        assert_eq!(
            git_capture(&main, &["symbolic-ref", "--short", "HEAD"]),
            branch_before
        );
        let (errs4, _) = run_turn(&store, cid, "bash pwd local").await;
        assert!(errs4.is_empty(), "turn 4 errors: {errs4:?}");
        let main_str = main.to_string_lossy().into_owned();
        let chat_final = storage
            .chats()
            .get_chat(cid)
            .await
            .unwrap_or_else(|e| panic!("get_chat final: {e}"));
        let bash_outputs: Vec<&str> = chat_final
            .messages()
            .iter()
            .filter(|m| m.content().contains("[tool bash"))
            .map(|m| m.content())
            .collect();
        assert!(
            bash_outputs.len() >= 2,
            "two bash outputs stored, got {bash_outputs:?}"
        );
        assert!(
            bash_outputs.last().is_some_and(|s| s.contains(&main_str)),
            "last pwd in main: {bash_outputs:?}"
        );
    });
}

#[test]
fn wt3_missing_worktree_dir_refuses_with_notice_zero_writes_and_zero_engine_calls() {
    crate::runtime::tokio_runtime().block_on(async {
        let tmp = TempGuard::new("wt-missing");
        let main = tmp.0.join("repo");
        init_fixture_repo(&main);
        let head_before = git_capture(&main, &["rev-parse", "HEAD"]);
        let missing_wt = tmp.0.join("vanished-worktree");

        let engine = ScriptedToolEngine::new(vec![tool_turn(
            1,
            "write",
            r#"{"file_path":"should-never-write.txt","content":"nope"}"#,
        )]);
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("in_memory: {e}"));
        let store = build_store(&storage, &tmp.0.join("app"), engine.clone());
        let cid = make_chat_with_dir(&store, &main).await;
        store
            .set_chat_worktree_binding(
                cid,
                ExecutionStrategy::Worktree,
                Some(missing_wt.to_string_lossy().into_owned()),
            )
            .await
            .unwrap_or_else(|e| panic!("bind worktree failed: {e}"));

        let (errs, count) = run_turn(&store, cid, "try to write in missing worktree").await;
        assert!(
            errs.iter().any(|e| e.contains(WORKTREE_UNAVAILABLE_NOTICE)),
            "expected non-secret worktree notice error, got errs={errs:?} count={count}"
        );
        assert_eq!(
            engine.call_count(),
            0,
            "engine never called when worktree dir missing"
        );
        assert!(
            !missing_wt.exists(),
            "missing worktree dir NOT recreated by resolve_roots create_dir_all"
        );
        assert!(
            !main.join("should-never-write.txt").exists(),
            "0 writes in main checkout"
        );
        assert_eq!(
            git_capture(&main, &["status", "--porcelain"]),
            "",
            "main checkout untouched"
        );
        assert_eq!(git_capture(&main, &["rev-parse", "HEAD"]), head_before);
    });
}

//! W7 regression tests for `/compact` (`compact_chat`) GPUI-to-tokio runtime bridge.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use futures::stream::BoxStream;
use futures::StreamExt;
use tessari_chat_core::chats::Role;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};

use crate::hook_test_support::{build_store, open_storage, TempDir};

const CHILD_ENV: &str = "TESSARI_COMPACT_CHILD";

struct TimerSummaryEngine {
    calls: AtomicUsize,
}

impl Engine for TimerSummaryEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let first = futures::stream::once(async {
            tokio::time::sleep(std::time::Duration::from_millis(0)).await;
            Ok(EngineEvent::Token {
                delta: "COMPACT SUMMARY".to_string(),
            })
        });
        let rest = futures::stream::iter(vec![Ok(EngineEvent::Done)]);
        Box::pin(first.chain(rest))
    }
}

fn run_compact_child_body() {
    assert!(
        tokio::runtime::Handle::try_current().is_err(),
        "child must run compact_chat from a non-tokio executor thread"
    );
    let dir = TempDir::new("compact-bridge");
    let (store, chat_id, engine) = crate::runtime::tokio_runtime().block_on(async {
        let storage = open_storage(&dir.0).await;
        let chat = storage
            .chats()
            .create_chat(Some("compact bridge test".to_string()), None)
            .await
            .unwrap_or_else(|e| panic!("create chat: {e}"));
        for i in 0..26 {
            let role = if i % 2 == 0 {
                Role::User
            } else {
                Role::Assistant
            };
            storage
                .chats()
                .append_message_with_reasoning(
                    chat.id(),
                    role,
                    format!("message {i} content for compaction summary"),
                    Vec::new(),
                    None,
                )
                .await
                .unwrap_or_else(|e| panic!("append message {i}: {e}"));
        }
        let engine = Arc::new(TimerSummaryEngine {
            calls: AtomicUsize::new(0),
        });
        let store = build_store(&dir.0, &storage, engine.clone());
        (store, chat.id(), engine)
    });

    assert!(
        tokio::runtime::Handle::try_current().is_err(),
        "compact_chat must be driven from a non-tokio executor (like GPUI cx.spawn)"
    );
    let result = futures::executor::block_on(store.compact_chat(chat_id));
    assert_eq!(
        result,
        Ok(true),
        "compact_chat from non-tokio executor must complete compaction, got {result:?}"
    );
    assert_eq!(
        engine.calls.load(Ordering::SeqCst),
        1,
        "summary model stream must actually be polled once (control against early return)"
    );
    assert!(
        store
            .compactions
            .lock()
            .map(|m| m.contains_key(&chat_id))
            .unwrap_or(false),
        "Compaction entry must be recorded for chat"
    );
    println!("COMPACT_CHILD_DONE");
    let _ = std::io::stdout().flush();
}

#[test]
fn compact_chat_runs_from_non_tokio_executor_without_reactor_panic() {
    if std::env::var_os(CHILD_ENV).is_some() {
        run_compact_child_body();
        return;
    }

    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("current_exe: {e}"));
    let out = std::process::Command::new(exe)
        .arg("--exact")
        .arg("store::compact_bridge_tests::compact_chat_runs_from_non_tokio_executor_without_reactor_panic")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .output()
        .unwrap_or_else(|e| panic!("spawn current_exe child: {e}"));
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();

    assert!(
        out.status.success(),
        "compact_chat child process must exit cleanly (no panic/SIGABRT); status={:?}\nstdout={stdout}\nstderr={stderr}",
        out.status.code()
    );
    assert!(
        !stderr.contains("no reactor running") && !stderr.contains("Handle::current"),
        "compact_chat must not panic on tokio reactor lookup off runtime; stderr={stderr}"
    );
    assert!(
        stdout.contains("COMPACT_CHILD_DONE"),
        "child marker COMPACT_CHILD_DONE must be printed (real compaction executed); stdout={stdout}"
    );
}

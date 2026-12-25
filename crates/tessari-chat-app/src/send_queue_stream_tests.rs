//! Integration tests of real `StorageStore::stream_reply` with `SendQueue` FIFO drain.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures::stream::{self, BoxStream, StreamExt};
use tessari_chat_core::chats::Role;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;
use tessari_chat_ui::send_queue::{QueueEffect, SendQueue};
use tessari_chat_ui::views::ChatStore;
use tessari_chat_ui::ComposerMode;

use crate::store::{StorageServices, StorageStore};

struct TurnGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

struct InFlightStream {
    inner: BoxStream<'static, tessari_chat_core::Result<EngineEvent>>,
    _guard: TurnGuard,
}

impl futures::Stream for InFlightStream {
    type Item = tessari_chat_core::Result<EngineEvent>;
    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = self.get_mut();
        std::pin::Pin::new(&mut this.inner).poll_next(cx)
    }
}

struct ScriptedGateEngine {
    in_flight: Arc<AtomicUsize>,
    max_in_flight: AtomicUsize,
    gates: Mutex<Vec<tokio::sync::oneshot::Sender<()>>>,
    user_prompts: Mutex<Vec<String>>,
    started_tx: tokio::sync::mpsc::UnboundedSender<usize>,
}

struct EngineBundle {
    engine: Arc<ScriptedGateEngine>,
    started_rx: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<usize>>,
}

impl EngineBundle {
    fn new() -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        Self {
            engine: Arc::new(ScriptedGateEngine {
                in_flight: Arc::new(AtomicUsize::new(0)),
                max_in_flight: AtomicUsize::new(0),
                gates: Mutex::new(Vec::new()),
                user_prompts: Mutex::new(Vec::new()),
                started_tx: tx,
            }),
            started_rx: tokio::sync::Mutex::new(rx),
        }
    }

    fn release_front(&self) -> bool {
        if let Ok(mut g) = self.engine.gates.lock() {
            if !g.is_empty() {
                let tx = g.remove(0);
                return tx.send(()).is_ok();
            }
        }
        false
    }

    fn in_flight(&self) -> usize {
        self.engine.in_flight.load(Ordering::SeqCst)
    }
}

impl Engine for ScriptedGateEngine {
    fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        let cur = self
            .in_flight
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        let mut prev_max = self.max_in_flight.load(Ordering::SeqCst);
        while cur > prev_max {
            match self.max_in_flight.compare_exchange(
                prev_max,
                cur,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(observed) => prev_max = observed,
            }
        }
        let last_user = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role() == Role::User)
            .map(|m| m.content().to_string())
            .unwrap_or_default();
        let call_idx = if let Ok(mut prompts) = self.user_prompts.lock() {
            prompts.push(last_user.clone());
            prompts.len()
        } else {
            0
        };
        let _ = self.started_tx.send(call_idx);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        if let Ok(mut g) = self.gates.lock() {
            g.push(tx);
        }
        let reply_text = format!("reply-to:{last_user}");
        let inner: BoxStream<'static, tessari_chat_core::Result<EngineEvent>> = Box::pin(
            stream::once(async move {
                let _ = rx.await;
                Ok(EngineEvent::Token { delta: reply_text })
            })
            .chain(stream::iter(vec![Ok(EngineEvent::Done)])),
        );
        Box::pin(InFlightStream {
            inner,
            _guard: TurnGuard {
                counter: self.in_flight.clone(),
            },
        })
    }

    fn context_window(&self) -> Option<u64> {
        None
    }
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
        EngineId::new("scripted-gate"),
        "scripted-gate".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
}

fn temp_base(tag: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!("tessari-mq2-{tag}-{}-{n}", std::process::id()))
}

async fn drain_one_stream(
    mut s: futures::stream::BoxStream<
        'static,
        std::result::Result<tessari_chat_ui::views::StreamEvent, String>,
    >,
) -> usize {
    let mut count = 0usize;
    let fut = async {
        while let Some(ev) = s.next().await {
            if ev.is_err() {
                panic!("unexpected stream error: {ev:?}");
            }
            count = count.saturating_add(1);
        }
    };
    let timeout_res = tokio::time::timeout(std::time::Duration::from_secs(10), fut).await;
    assert!(timeout_res.is_ok(), "stream drain timed out");
    count
}

async fn wait_for_started(bundle: &EngineBundle, want_count: usize) {
    let mut rx = bundle.started_rx.lock().await;
    let res = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(idx) = rx.recv().await {
            if idx >= want_count {
                return;
            }
        }
        panic!("started channel closed early");
    })
    .await;
    assert!(
        res.is_ok(),
        "timed out waiting for engine call {want_count}"
    );
}

#[test]
fn mq2_store_stream_reply_fifo_queue_no_double_user_rows_and_no_overlap() {
    crate::runtime::tokio_runtime().block_on(async {
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("in_memory storage: {e}"));
        let base = temp_base("fifo");
        let bundle = EngineBundle::new();
        let store = build_store(&storage, &base, bundle.engine.clone());
        let chat = store
            .create_chat(None)
            .await
            .unwrap_or_else(|e| panic!("create_chat: {e}"));
        let cid = chat.id();

        let mut q = SendQueue::new();
        // Turn 1 sent while idle (bypasses queue).
        let s1 = store.stream_reply(
            cid,
            "user-1".to_string(),
            Vec::new(),
            ComposerMode::ChatOnly,
            Default::default(),
            None,
        );
        // While turn 1 is streaming, user submits 3 more drafts -> enqueue with 0 premature rows.
        for text in ["user-2", "user-3", "user-4"] {
            q.enqueue(cid, text.to_string(), Vec::new(), None);
        }
        assert_eq!(q.len(cid), 3);
        assert_eq!(
            q.items(cid)
                .iter()
                .map(|i| i.text.as_str())
                .collect::<Vec<_>>(),
            vec!["user-2", "user-3", "user-4"]
        );
        {
            let rows = storage
                .chats()
                .get_chat(cid)
                .await
                .unwrap_or_else(|e| panic!("get_chat before release: {e}"));
            let user_rows: Vec<&str> = rows
                .messages()
                .iter()
                .filter(|m| m.role() == Role::User)
                .map(|m| m.content())
                .collect();
            assert!(
                user_rows.is_empty() || user_rows == vec!["user-1"],
                "0 premature queued rows: {user_rows:?}"
            );
        }

        wait_for_started(&bundle, 1).await;
        assert!(bundle.release_front(), "release turn 1");
        let n1 = drain_one_stream(s1).await;
        assert!(n1 > 0, "turn 1 produced events");

        // Quiescence seam -> dispatch item 2 -> wait engine started -> release -> drain -> item 3 -> item 4.
        let mut order = vec!["user-1".to_string()];
        let current_cid = cid;
        loop {
            let next = q.on_turn_quiesced(current_cid, true);
            let Some(QueueEffect::Start(item)) = next else {
                break;
            };
            assert_eq!(item.chat_id, cid, "never routed to another chat");
            let text = item.text.clone();
            order.push(text);
            let s = store.stream_reply(
                item.chat_id,
                item.text,
                item.attachments,
                ComposerMode::ChatOnly,
                Default::default(),
                item.skill,
            );
            wait_for_started(&bundle, order.len()).await;
            assert!(
                bundle.release_front(),
                "release next queued turn {}",
                order.len()
            );
            drain_one_stream(s).await;
        }
        assert_eq!(order, vec!["user-1", "user-2", "user-3", "user-4"]);
        assert_eq!(
            bundle.engine.max_in_flight.load(Ordering::SeqCst),
            1,
            "never 2 concurrent engine calls"
        );

        let final_chat = storage
            .chats()
            .get_chat(cid)
            .await
            .unwrap_or_else(|e| panic!("get_chat final: {e}"));
        let user_rows: Vec<&str> = final_chat
            .messages()
            .iter()
            .filter(|m| m.role() == Role::User)
            .map(|m| m.content())
            .collect();
        assert_eq!(
            user_rows,
            vec!["user-1", "user-2", "user-3", "user-4"],
            "each queued text EXACTLY ONCE in DB"
        );
        assert_eq!(bundle.in_flight(), 0);
        assert_eq!(q.enqueued_total(), 3);
        assert_eq!(q.dispatched_total(), 3);
        assert!(q.loss_accounting_holds());
    });
}

#[test]
fn mq2_store_switch_chat_during_queue_never_crosses_chat_boundaries() {
    crate::runtime::tokio_runtime().block_on(async {
        let storage = Storage::in_memory()
            .await
            .unwrap_or_else(|e| panic!("in_memory storage: {e}"));
        let base = temp_base("switch");
        let bundle = EngineBundle::new();
        let store = build_store(&storage, &base, bundle.engine.clone());
        let chat_a = store
            .create_chat(None)
            .await
            .unwrap_or_else(|e| panic!("chat A: {e}"))
            .id();
        let chat_b = store
            .create_chat(None)
            .await
            .unwrap_or_else(|e| panic!("chat B: {e}"))
            .id();

        // A already streaming turn a-1; user switches to B and types b-1 (enqueued into B, not sent into A/B immediately).
        let sa1 = store.stream_reply(
            chat_a,
            "a-1".to_string(),
            Vec::new(),
            ComposerMode::ChatOnly,
            Default::default(),
            None,
        );
        let mut q = SendQueue::new();
        q.enqueue(chat_a, "a-2".to_string(), Vec::new(), None);
        q.enqueue(chat_b, "b-1".to_string(), Vec::new(), None);
        q.enqueue(chat_b, "b-2".to_string(), Vec::new(), None);

        wait_for_started(&bundle, 1).await;
        assert!(bundle.release_front());
        drain_one_stream(sa1).await;

        // Drain A's remaining queue through real stream_reply.
        while let Some(QueueEffect::Start(it)) = q.on_turn_quiesced(chat_a, true) {
            assert_eq!(it.chat_id, chat_a);
            let want_idx = 2usize;
            let s = store.stream_reply(
                it.chat_id,
                it.text,
                it.attachments,
                ComposerMode::ChatOnly,
                Default::default(),
                it.skill,
            );
            wait_for_started(&bundle, want_idx).await;
            assert!(bundle.release_front());
            drain_one_stream(s).await;
        }
        // User is viewing chat B (idle slot): B items dispatched with item.chat_id == chat_b.
        let mut b_dispatched = 0usize;
        let bkick = q.kick_if_idle(chat_b, false);
        let mut next_opt = bkick.into_iter().next();
        while let Some(QueueEffect::Start(it)) = next_opt {
            assert_eq!(it.chat_id, chat_b);
            b_dispatched = b_dispatched.saturating_add(1);
            let s = store.stream_reply(
                it.chat_id,
                it.text,
                it.attachments,
                ComposerMode::ChatOnly,
                Default::default(),
                it.skill,
            );
            wait_for_started(&bundle, 2 + b_dispatched).await;
            assert!(bundle.release_front());
            drain_one_stream(s).await;
            next_opt = q.on_turn_quiesced(chat_b, true);
        }

        let ca = storage
            .chats()
            .get_chat(chat_a)
            .await
            .unwrap_or_else(|e| panic!("read A: {e}"));
        let cb = storage
            .chats()
            .get_chat(chat_b)
            .await
            .unwrap_or_else(|e| panic!("read B: {e}"));
        let a_users: Vec<&str> = ca
            .messages()
            .iter()
            .filter(|m| m.role() == Role::User)
            .map(|m| m.content())
            .collect();
        let b_users: Vec<&str> = cb
            .messages()
            .iter()
            .filter(|m| m.role() == Role::User)
            .map(|m| m.content())
            .collect();
        assert_eq!(a_users, vec!["a-1", "a-2"]);
        assert_eq!(b_users, vec!["b-1", "b-2"]);
        assert_eq!(bundle.engine.max_in_flight.load(Ordering::SeqCst), 1);
        assert_eq!(bundle.in_flight(), 0);
        assert!(q.loss_accounting_holds());
    });
}

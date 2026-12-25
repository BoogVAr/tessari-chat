//! Shared fixtures for cloud engine store integration tests.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;
use tessari_chat_infrastructure::models_discovery::ModelDiscovery;
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;

use crate::mcp_manager_http_fixture::LHttpResp;
use crate::store::{StorageServices, StorageStore};

pub(crate) const KEY: &str = "test-key-0001";

pub(crate) struct NoopEngine;

impl tessari_chat_core::engines::Engine for NoopEngine {
    fn stream_chat(
        &self,
        _request: tessari_chat_core::engines::ChatRequest,
    ) -> futures::stream::BoxStream<
        '_,
        tessari_chat_core::Result<tessari_chat_core::engines::EngineEvent>,
    > {
        Box::pin(futures::stream::iter(vec![Ok(
            tessari_chat_core::engines::EngineEvent::Done,
        )]))
    }
}

pub(crate) struct TempDirGuard(pub(crate) PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) async fn make_store() -> (StorageStore, Storage, TempDirGuard) {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("in-memory storage: {e}"));
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    static DIR_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = DIR_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "tessari-cloud-eng-test-{}-{seq}",
        std::process::id(),
    ));
    std::fs::create_dir_all(&root).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let store = StorageStore::new(
        services,
        root.join("engines"),
        Vec::new(),
        Arc::new(NoopEngine),
        EngineId::new("fake"),
        "fake".to_string(),
        ModelDiscovery::default(),
    );
    (store, storage, TempDirGuard(root))
}

pub(crate) fn err_of(r: std::result::Result<String, String>, what: &str) -> String {
    match r {
        Ok(v) => panic!("expected Err for {what}, got Ok({v})"),
        Err(e) => e,
    }
}

pub(crate) async fn ok_or_panic<T>(r: std::result::Result<T, String>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("expected Ok, got Err({e})"),
    }
}

pub(crate) fn sse_chunk(text: &str, finish: Option<&str>) -> String {
    format!(
        "data: {}\n\n",
        json!({
            "id": "x", "object": "chat.completion.chunk", "created": 1, "model": "m",
            "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": finish}]
        })
    )
}

pub(crate) fn sse_reply_raw(body: String) -> LHttpResp {
    LHttpResp::Raw {
        status: 200,
        headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
        body: body.into_bytes(),
    }
}

pub(crate) async fn run_text_stream(
    store: &StorageStore,
    chat_id: tessari_chat_types::ChatId,
    text: &str,
) -> Vec<std::result::Result<tessari_chat_ui::views::StreamEvent, String>> {
    use futures::StreamExt;
    use tessari_chat_ui::views::ChatStore;
    let fut = async {
        let mut s = store.stream_reply(
            chat_id,
            text.to_string(),
            Vec::new(),
            tessari_chat_ui::ComposerMode::ChatOnly,
            tessari_chat_ui::ComposerEffort::High,
            None,
        );
        let mut out = Vec::new();
        while let Some(ev) = s.next().await {
            out.push(ev);
            if out.len() > 300 {
                break;
            }
        }
        out
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), fut)
        .await
        .unwrap_or_else(|_| panic!("stream_reply timed out"))
}

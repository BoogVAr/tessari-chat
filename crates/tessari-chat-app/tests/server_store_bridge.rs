//! Integration tests for StorageStore <-> local model server manager bridge.

use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, BoxStream};
use tessari_chat_app::{StorageServices, StorageStore};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_infrastructure::server::ServerSettings;
use tessari_chat_storage::Storage;
use tessari_chat_types::EngineId;
use tessari_chat_ui::views::ChatStore;

struct FakeBridgeEngine;

impl Engine for FakeBridgeEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        Box::pin(stream::iter(vec![
            Ok(EngineEvent::Token {
                delta: "from-bridge".to_string(),
            }),
            Ok(EngineEvent::Usage {
                prompt_tokens: 3,
                completion_tokens: 5,
                reasoning_tokens: 0,
            }),
            Ok(EngineEvent::FinishReason {
                reason: "stop".to_string(),
            }),
            Ok(EngineEvent::Done),
        ]))
    }
}

fn services(storage: &Storage) -> StorageServices {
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

fn make_store(services: StorageServices, tag: &str) -> StorageStore {
    let root =
        std::env::temp_dir().join(format!("tessari-srv-bridge-{tag}-{}", std::process::id()));
    StorageStore::new(
        services,
        root.join("engines"),
        Vec::new(),
        Arc::new(FakeBridgeEngine),
        EngineId::new("fake-bridge"),
        "loaded-bridge-model".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    )
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind free port");
    let p = l.local_addr().expect("addr").port();
    drop(l);
    p
}

async fn raw_http(port: u16, method: &str, path: &str, body: &str) -> (u16, String) {
    let method = method.to_string();
    let path = path.to_string();
    let body = body.to_string();
    tokio::task::spawn_blocking(move || {
        let mut s = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).expect("tcp connect");
        s.set_read_timeout(Some(Duration::from_secs(5))).expect("rt");
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).expect("write");
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).expect("read");
        let text = String::from_utf8_lossy(&buf).to_string();
        let (head, b) = text.split_once("\r\n\r\n").unwrap_or(("", ""));
        let code = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        (code, b.to_string())
    })
    .await
    .expect("join tcp")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bridge_persists_serves_live_restarts_and_stops_cleanly() {
    let storage = Storage::in_memory().await.expect("in-memory storage");
    let store = make_store(services(&storage), "main");
    let port = free_port();

    let cfg = tessari_chat_ui::ServerSettingsData {
        port,
        ..Default::default()
    };
    store
        .server_save_settings(cfg.clone())
        .await
        .expect("save settings");

    // A separate StorageStore sharing the same DB sees persisted settings.
    let store2 = make_store(services(&storage), "second");
    let snap2 = store2.server_snapshot().await.expect("snap2");
    assert_eq!(
        snap2.settings.port, port,
        "settings persisted across store instances"
    );

    let started = store.server_start(cfg).await.expect("server start");
    assert!(started.running && started.api_listening && started.model_ready);
    assert_eq!(started.model_id.as_deref(), Some("loaded-bridge-model"));
    assert_eq!(started.port, port);

    let body =
        "{\"model\":\"loaded-bridge-model\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}";
    let (code, resp_body) = raw_http(port, "POST", "/v1/chat/completions", body).await;
    assert_eq!(code, 200, "chat HTTP 200 body={resp_body}");
    assert!(resp_body.contains("from-bridge"), "{resp_body}");

    let snap = store.server_snapshot().await.expect("snap after request");
    assert_eq!(snap.stats.completed, 1, "activity completed counted");
    assert_eq!(snap.rows.len(), 1);
    assert_eq!(snap.stats.errors, 0);
    let snippet = snap.snippets.chat_completions.clone();
    assert!(
        snippet.contains(&format!("127.0.0.1:{port}/v1/chat/completions")),
        "snapshot snippet carries real base URL: {snippet}"
    );
    let out = tokio::task::spawn_blocking(move || {
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(snippet)
            .output()
            .expect("sh curl")
    })
    .await
    .expect("join curl");
    assert!(
        out.status.success(),
        "stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("from-bridge"));

    // Changing prefix while running restarts listener on new prefix with same settings otherwise.
    let mut changed = snap.settings.clone();
    changed.api_prefix = "/api/v2".to_string();
    store
        .server_save_settings(changed)
        .await
        .expect("save changed prefix");
    let (code_v2, body_v2) = raw_http(port, "GET", "/api/v2/models", "").await;
    assert_eq!(code_v2, 200);
    assert!(body_v2.contains("loaded-bridge-model"));
    let (code_old, _) = raw_http(port, "GET", "/v1/models", "").await;
    assert_eq!(code_old, 404, "old prefix retired after prefix change");

    store.server_clear_activity().await.expect("clear activity");
    let cleared = store.server_snapshot().await.expect("snap cleared");
    assert_eq!(cleared.stats.requests, 0);
    assert!(cleared.rows.is_empty());

    store.server_stop().await.expect("stop");
    assert!(
        !store
            .server_snapshot()
            .await
            .expect("stopped snap")
            .status
            .running
    );
    store
        .server_start(snap.settings.clone())
        .await
        .expect("restart same port after stop");
    store.shutdown().await.expect("store shutdown");
    assert!(
        !store
            .server_snapshot()
            .await
            .expect("after shutdown")
            .status
            .running,
        "store shutdown stops HTTP listener"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn autostart_respects_persisted_auto_start_flag() {
    let storage = Storage::in_memory().await.expect("in-memory storage");
    let settings_service = storage.settings();
    let cfg = ServerSettings {
        auto_start: true,
        port: 0,
        ..Default::default()
    };
    settings_service
        .set("server_settings", &cfg)
        .await
        .expect("pre-set auto_start settings");

    let store = make_store(services(&storage), "auto");
    store.autostart_server().await.expect("autostart run");
    let snap = store.server_snapshot().await.expect("snap auto");
    assert!(
        snap.status.running && snap.status.port > 0,
        "auto_start bound listener"
    );
    store.shutdown().await.expect("shutdown");

    let storage_off = Storage::in_memory().await.expect("storage off");
    let store_off = make_store(services(&storage_off), "off");
    store_off.autostart_server().await.expect("autostart off");
    assert!(
        !store_off
            .server_snapshot()
            .await
            .expect("snap off")
            .status
            .running,
        "default auto_start=false leaves listener off"
    );
}

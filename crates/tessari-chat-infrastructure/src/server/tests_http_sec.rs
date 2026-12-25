//! Security, rate limit, concurrency and configuration guard HTTP tests.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use futures::stream::{self, BoxStream};
use serde_json::{json, Value};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::EngineId;

use super::http::start_http_server;
use super::tests_http::{post_json, provider_with_engine};
use super::{LoadedModel, ModelProvider, RequestTelemetry, ServerSettings};

fn telemetry() -> Arc<RequestTelemetry> {
    Arc::new(RequestTelemetry::new())
}

async fn raw_http(port: u16, request_text: String) -> (u16, String) {
    tokio::task::spawn_blocking(move || {
        let addr = format!("127.0.0.1:{port}");
        let mut stream = std::net::TcpStream::connect(addr).expect("tcp connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .expect("rt");
        stream
            .set_write_timeout(Some(Duration::from_secs(4)))
            .expect("wt");
        stream
            .write_all(request_text.as_bytes())
            .expect("write request");
        let mut buf = Vec::new();
        stream
            .read_to_end(&mut buf)
            .expect("read response to close");
        let text = String::from_utf8_lossy(&buf).to_string();
        let first = text.lines().next().unwrap_or("");
        let code = first
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (code, text)
    })
    .await
    .expect("blocking tcp joined")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auth_envelopes_both_headers_and_no_secret_leak() {
    let server = start_http_server(
        ServerSettings {
            port: 0,
            api_key: "secret-key-123".to_string(),
            ..Default::default()
        },
        super::tests_http::default_provider(Arc::new(Mutex::new(Vec::new()))),
        telemetry(),
    )
    .await
    .expect("bind");
    let base = format!("http://127.0.0.1:{}", server.port());
    let client = reqwest::Client::new();

    let abody =
        json!({"model":"test-model","max_tokens":32,"messages":[{"role":"user","content":"hi"}]});
    let (st, hdrs, txt) = post_json(&client, &format!("{base}/v1/messages"), &abody, &[]).await;
    assert_eq!(st.as_u16(), 401, "{txt}");
    assert!(!txt.contains("secret-key-123"), "API key leaked in body");
    let av: Value = serde_json::from_str(&txt).expect("anth err json");
    assert_eq!(av["type"], "error");
    assert!(av["error"]["type"].as_str().is_some());
    let _ = hdrs;

    let cbody = json!({"model":"test-model","messages":[{"role":"user","content":"hi"}]});
    let (st, _, txt) = post_json(
        &client,
        &format!("{base}/v1/chat/completions"),
        &cbody,
        &[("Authorization", "Bearer wrong-key")],
    )
    .await;
    assert_eq!(st.as_u16(), 401);
    assert!(!txt.contains("secret-key-123"));
    let ov: Value = serde_json::from_str(&txt).expect("openai err json");
    assert!(ov["error"]["code"].as_str().is_some());

    let (st, _, _) = post_json(
        &client,
        &format!("{base}/v1/messages"),
        &abody,
        &[
            ("x-api-key", "secret-key-123"),
            ("anthropic-version", "2023-06-01"),
        ],
    )
    .await;
    assert_eq!(st.as_u16(), 200, "x-api-key accepted");
    let (st, _, _) = post_json(
        &client,
        &format!("{base}/v1/chat/completions"),
        &cbody,
        &[("Authorization", "Bearer secret-key-123")],
    )
    .await;
    assert_eq!(st.as_u16(), 200, "Bearer accepted");

    server.stop().await.expect("stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_raw_socket_cors_preflight_and_http_errors() {
    let server = start_http_server(
        ServerSettings {
            port: 0,
            max_body_bytes: 1024,
            ..Default::default()
        },
        super::tests_http::default_provider(Arc::new(Mutex::new(Vec::new()))),
        telemetry(),
    )
    .await
    .expect("bind");
    let port = server.port();
    let base = format!("http://127.0.0.1:{port}");

    let (code, _) = raw_http(
        port,
        "POST /v1/chat/completions HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}".to_string(),
    )
    .await;
    assert_eq!(code, 403, "evil Host refused");
    for good in [format!("127.0.0.1:{port}"), format!("localhost:{port}")] {
        let (code, _) = raw_http(
            port,
            format!("GET /v1/models HTTP/1.1\r\nHost: {good}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert_eq!(code, 200, "Host {good} allowed");
    }
    let (code, _) = raw_http(
        port,
        format!(
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1.evil.com:{port}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert_eq!(code, 403);

    let client = reqwest::Client::new();
    let pre = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{base}/v1/chat/completions"),
        )
        .header("Origin", "http://localhost:3000")
        .header("Access-Control-Request-Method", "POST")
        .send()
        .await
        .expect("preflight");
    assert_eq!(pre.status().as_u16(), 204);
    assert_eq!(
        pre.headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("http://localhost:3000")
    );
    let bad_pre = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{base}/v1/chat/completions"),
        )
        .header("Origin", "https://evil.example")
        .send()
        .await
        .expect("bad pre");
    assert_eq!(bad_pre.status().as_u16(), 403);

    let wrong_method = client
        .get(format!("{base}/v1/chat/completions"))
        .send()
        .await
        .expect("get chat");
    assert_eq!(wrong_method.status().as_u16(), 405);
    assert!(wrong_method
        .headers()
        .get("allow")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .contains("POST"));
    assert_eq!(
        client
            .get(format!("{base}/v1/unknown"))
            .send()
            .await
            .expect("404")
            .status()
            .as_u16(),
        404
    );
    let plain = client
        .post(format!("{base}/v1/chat/completions"))
        .header("content-type", "text/plain")
        .body("hi")
        .send()
        .await
        .expect("415");
    assert_eq!(plain.status().as_u16(), 415);
    let badjson = client
        .post(format!("{base}/v1/chat/completions"))
        .header("content-type", "application/json")
        .body("{not json")
        .send()
        .await
        .expect("400");
    assert_eq!(badjson.status().as_u16(), 400);
    let big = json!({"model":"m","messages":[{"role":"user","content":"x".repeat(4096)}]});
    let (st, _, _) = post_json(&client, &format!("{base}/v1/chat/completions"), &big, &[]).await;
    assert_eq!(st.as_u16(), 413, "body over max_body_bytes -> 413");

    server.stop().await.expect("stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rate_limit_429_and_health_exempt() {
    let server = start_http_server(
        ServerSettings {
            port: 0,
            rate_limit_per_min: 2,
            ..Default::default()
        },
        super::tests_http::default_provider(Arc::new(Mutex::new(Vec::new()))),
        telemetry(),
    )
    .await
    .expect("bind");
    let base = format!("http://127.0.0.1:{}", server.port());
    let client = reqwest::Client::new();
    for _ in 0..2 {
        assert!(client
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .expect("ok")
            .status()
            .is_success());
    }
    let third = client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .expect("429");
    assert_eq!(third.status().as_u16(), 429);
    assert!(third.headers().get("retry-after").is_some());
    assert!(client
        .get(format!("{base}/health"))
        .send()
        .await
        .expect("health")
        .status()
        .is_success());
    server.stop().await.expect("stop");
}

struct LatchEngine {
    active: Arc<AtomicUsize>,
    max_seen: Arc<AtomicUsize>,
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    released: Arc<AtomicBool>,
}

impl Engine for LatchEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        self.active.fetch_add(1, Ordering::Relaxed);
        self.max_seen
            .fetch_max(self.active.load(Ordering::Relaxed), Ordering::Relaxed);
        let (active, started, release, released) = (
            Arc::clone(&self.active),
            Arc::clone(&self.started),
            Arc::clone(&self.release),
            Arc::clone(&self.released),
        );
        Box::pin(stream::once(async move {
            started.notify_waiters();
            if !released.load(Ordering::Acquire) {
                release.notified().await;
            }
            active.fetch_sub(1, Ordering::Relaxed);
            Ok(EngineEvent::Token {
                delta: "done".to_string(),
            })
        }))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lan_guard_port_in_use_in_flight_bound_and_live_model_switch() {
    let bad = start_http_server(
        ServerSettings {
            port: 0,
            share_lan: true,
            ..Default::default()
        },
        super::tests_http::default_provider(Arc::new(Mutex::new(Vec::new()))),
        telemetry(),
    )
    .await;
    assert!(bad.is_err(), "LAN share without API key refused");

    let first = start_http_server(
        ServerSettings {
            port: 0,
            ..Default::default()
        },
        super::tests_http::default_provider(Arc::new(Mutex::new(Vec::new()))),
        telemetry(),
    )
    .await
    .expect("first bind");
    let used_port = first.port();
    let second = start_http_server(
        ServerSettings {
            port: used_port,
            ..Default::default()
        },
        super::tests_http::default_provider(Arc::new(Mutex::new(Vec::new()))),
        telemetry(),
    )
    .await;
    assert!(second.is_err(), "port already bound refused with error");
    first.stop().await.expect("first stop");

    // Gated engine proves max_in_flight=1 never runs >1 engine stream and rejects excess backlog.
    let active = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let released = Arc::new(AtomicBool::new(false));
    let latch = Arc::new(LatchEngine {
        active: Arc::clone(&active),
        max_seen: Arc::clone(&max_seen),
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        released: Arc::clone(&released),
    });
    let gated_server = start_http_server(
        ServerSettings {
            port: 0,
            max_in_flight: 1,
            ..Default::default()
        },
        provider_with_engine(latch, "gated"),
        telemetry(),
    )
    .await
    .expect("gated bind");
    let gurl = format!(
        "http://127.0.0.1:{}/v1/chat/completions",
        gated_server.port()
    );
    let client = Arc::new(reqwest::Client::new());
    let c1 = Arc::clone(&client);
    let u1 = gurl.clone();
    let h1 = tokio::spawn(async move {
        c1.post(u1)
            .json(&json!({"model":"m","messages":[{"role":"user","content":"a"}]}))
            .send()
            .await
            .map(|r| r.status().as_u16())
    });
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("request 1 reached engine");

    let c2 = Arc::clone(&client);
    let u2 = gurl.clone();
    let mut h2 = tokio::spawn(async move {
        let r = c2
            .post(u2)
            .json(&json!({"model":"m","messages":[{"role":"user","content":"b"}]}))
            .send()
            .await
            .expect("r2");
        let status = r.status();
        let retry = r.headers().get("retry-after").is_some();
        (status.as_u16(), retry)
    });
    let c3 = Arc::clone(&client);
    let u3 = gurl.clone();
    let mut h3 = tokio::spawn(async move {
        let r = c3
            .post(u3)
            .json(&json!({"model":"m","messages":[{"role":"user","content":"c"}]}))
            .send()
            .await
            .expect("r3");
        let status = r.status();
        let retry = r.headers().get("retry-after").is_some();
        (status.as_u16(), retry)
    });
    let fast = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            r = &mut h2 => ("h2", r, &mut h3),
            r = &mut h3 => ("h3", r, &mut h2),
        }
    })
    .await
    .expect("excess backlog request rejected promptly");
    let (tag, res, _) = fast;
    let (code, retry) = res.expect("task done");
    assert_eq!(code, 503, "{tag} got busy 503");
    assert!(retry, "503 carries Retry-After header");
    assert_eq!(
        max_seen.load(Ordering::Relaxed),
        1,
        "never more than 1 engine stream"
    );

    released.store(true, Ordering::Release);
    release.notify_waiters();
    let slow = if tag == "h2" { h3.await } else { h2.await };
    assert_eq!(slow.expect("queued request finishes").0, 200);
    assert_eq!(h1.await.expect("first finishes").expect("http ok"), 200);
    gated_server.stop().await.expect("gated stop");

    // Live active model switch applies without restarting server.
    let label = Arc::new(RwLock::new("model-alpha".to_string()));
    let l2 = Arc::clone(&label);
    let provider: Arc<dyn ModelProvider> = Arc::new(move || {
        let l = l2.read().unwrap_or_else(|p| p.into_inner()).clone();
        async move {
            let eng: Arc<dyn Engine> = Arc::new(super::tests_http::FakeEngine {
                events: super::tests_http::sample_events(),
                captured: Arc::new(Mutex::new(Vec::new())),
            });
            Some(LoadedModel {
                engine: eng,
                engine_id: EngineId::new("fake"),
                label: l,
                context_window: None,
            })
        }
    });
    let mserver = start_http_server(
        ServerSettings {
            port: 0,
            ..Default::default()
        },
        provider,
        telemetry(),
    )
    .await
    .expect("mserver");
    let mbase = format!("http://127.0.0.1:{}", mserver.port());
    let m1: Value = client
        .get(format!("{mbase}/v1/models"))
        .send()
        .await
        .expect("m1")
        .json()
        .await
        .expect("m1j");
    assert_eq!(m1["data"][0]["id"], "model-alpha");
    *label.write().unwrap_or_else(|p| p.into_inner()) = "model-beta".to_string();
    let m2: Value = client
        .get(format!("{mbase}/v1/models"))
        .send()
        .await
        .expect("m2")
        .json()
        .await
        .expect("m2j");
    assert_eq!(m2["data"][0]["id"], "model-beta");
    mserver.stop().await.expect("mserver stop");
}

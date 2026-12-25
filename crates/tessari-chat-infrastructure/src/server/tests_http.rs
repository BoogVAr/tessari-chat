//! Loopback HTTP integration tests for Server endpoints, protocol wire and lifecycle.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::stream::{self, BoxStream};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::EngineId;

use super::http::start_http_server;
use super::{
    LoadedModel, ModelProvider, RequestFilter, RequestTelemetry, ServerManager, ServerSettings,
};

pub(super) struct FakeEngine {
    pub events: Vec<EngineEvent>,
    pub captured: Arc<Mutex<Vec<ChatRequest>>>,
}

impl Engine for FakeEngine {
    fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        self.captured
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(request);
        Box::pin(stream::iter(self.events.clone().into_iter().map(Ok)))
    }
}

pub(super) fn sample_events() -> Vec<EngineEvent> {
    vec![
        EngineEvent::Token {
            delta: "Hello ".to_string(),
        },
        EngineEvent::Token {
            delta: "world".to_string(),
        },
        EngineEvent::Usage {
            prompt_tokens: 7,
            completion_tokens: 4,
            reasoning_tokens: 0,
        },
        EngineEvent::FinishReason {
            reason: "stop".to_string(),
        },
        EngineEvent::Done,
    ]
}

pub(super) fn provider_with_engine(engine: Arc<dyn Engine>, label: &str) -> Arc<dyn ModelProvider> {
    let label = label.to_string();
    Arc::new(move || {
        let engine = Arc::clone(&engine);
        let label = label.clone();
        async move {
            Some(LoadedModel {
                engine,
                engine_id: EngineId::new("fake"),
                label,
                context_window: Some(32768),
            })
        }
    })
}

pub(super) fn default_provider(captured: Arc<Mutex<Vec<ChatRequest>>>) -> Arc<dyn ModelProvider> {
    provider_with_engine(
        Arc::new(FakeEngine {
            events: sample_events(),
            captured,
        }),
        "test-model",
    )
}

pub(super) async fn post_json(
    client: &reqwest::Client,
    url: &str,
    body: &Value,
    headers: &[(&str, &str)],
) -> (reqwest::StatusCode, reqwest::header::HeaderMap, String) {
    let mut rb = client.post(url).json(body);
    for (k, v) in headers {
        rb = rb.header(*k, *v);
    }
    let resp = rb.send().await.expect("HTTP request sent");
    let status = resp.status();
    let hdrs = resp.headers().clone();
    let text = resp.text().await.expect("body read");
    (status, hdrs, text)
}

pub(super) fn chat_body(stream: bool) -> Value {
    json!({
        "model": "test-model",
        "stream": stream,
        "messages": [{"role": "user", "content": "Hi there"}]
    })
}

async fn bind_same_port_after_stop(
    settings: ServerSettings,
    provider: Arc<dyn ModelProvider>,
) -> super::RunningServer {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut interval = tokio::time::interval(Duration::from_millis(25));
    loop {
        match start_http_server(
            settings.clone(),
            Arc::clone(&provider),
            Arc::new(RequestTelemetry::new()),
        )
        .await
        {
            Ok(srv) => return srv,
            Err(super::ServerError::Bind(msg))
                if msg.contains("Address already in use")
                    && tokio::time::Instant::now() < deadline =>
            {
                interval.tick().await;
            }
            Err(error) => panic!("rebind on freed server port failed: {error}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lifecycle_models_health_port_rebind_and_no_model() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let settings = ServerSettings {
        port: 0,
        ..Default::default()
    };
    let server = start_http_server(
        settings.clone(),
        default_provider(captured),
        Arc::new(RequestTelemetry::new()),
    )
    .await
    .expect("server binds ephemeral port");
    let port = server.port();
    assert!(port > 0);
    assert_eq!(server.settings().port, 0);
    let client = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}");

    let h = client
        .get(format!("{base}/health"))
        .send()
        .await
        .expect("health")
        .status();
    assert!(h.is_success());
    let r = client
        .get(format!("{base}/ready"))
        .send()
        .await
        .expect("ready")
        .status();
    assert!(r.is_success());
    let models: Value = serde_json::from_str(
        &client
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .expect("models")
            .text()
            .await
            .expect("models body"),
    )
    .expect("models json");
    assert_eq!(models["object"], "list");
    assert_eq!(models["data"][0]["id"], "test-model");

    server.stop().await.expect("stop frees socket");
    // Immediate same-port rebind proves listener socket was released.
    let rebound = bind_same_port_after_stop(
        ServerSettings {
            port,
            ..settings.clone()
        },
        default_provider(Arc::new(Mutex::new(Vec::new()))),
    )
    .await;
    rebound.stop().await.expect("second stop");

    // No active model -> listener still up, /ready 503, /v1/models empty, chat 503 model_not_loaded.
    let none_provider: Arc<dyn ModelProvider> = Arc::new(|| async { None });
    let srv2 = start_http_server(settings, none_provider, Arc::new(RequestTelemetry::new()))
        .await
        .expect("server binds without model");
    let base2 = format!("http://127.0.0.1:{}", srv2.port());
    assert_eq!(
        client
            .get(format!("{base2}/health"))
            .send()
            .await
            .expect("h2")
            .status()
            .as_u16(),
        200
    );
    assert_eq!(
        client
            .get(format!("{base2}/ready"))
            .send()
            .await
            .expect("r2")
            .status()
            .as_u16(),
        503
    );
    let (_, _, mtxt) = {
        let resp = client
            .get(format!("{base2}/v1/models"))
            .send()
            .await
            .expect("models2");
        assert!(resp.status().is_success());
        let s = resp.text().await.expect("t");
        (200, (), s)
    };
    let mv: Value = serde_json::from_str(&mtxt).expect("models empty json");
    assert_eq!(mv["data"].as_array().map(Vec::len), Some(0));
    let (st, _, body) = post_json(
        &client,
        &format!("{base2}/v1/chat/completions"),
        &chat_body(false),
        &[],
    )
    .await;
    assert_eq!(st.as_u16(), 503);
    let bv: Value = serde_json::from_str(&body).expect("err json");
    assert_eq!(bv["error"]["code"], "model_not_loaded");
    srv2.stop().await.expect("stop2");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_non_stream_sse_and_tools_and_manager_status() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let provider = default_provider(Arc::clone(&captured));
    let manager = ServerManager::new(Arc::clone(&provider));
    assert!(!manager.status().await.running);
    let st = manager
        .start(ServerSettings {
            port: 0,
            ..Default::default()
        })
        .await
        .expect("manager start");
    assert!(st.running && st.api_listening && st.model_ready);
    assert_eq!(st.model_id.as_deref(), Some("test-model"));
    assert!(st.base_url.ends_with("/v1"));

    let client = reqwest::Client::new();
    let url = format!("{}/chat/completions", st.base_url);
    let (code, _, body) = post_json(&client, &url, &chat_body(false), &[]).await;
    assert_eq!(code.as_u16(), 200, "body: {body}");
    let v: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(v["object"], "chat.completion");
    assert_eq!(v["choices"][0]["message"]["content"], "Hello world");
    assert_eq!(v["usage"]["prompt_tokens"], 7);

    let (code, hdrs, sse) = post_json(&client, &url, &chat_body(true), &[]).await;
    assert_eq!(code.as_u16(), 200);
    assert!(hdrs
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .starts_with("text/event-stream"));
    assert!(
        sse.contains("data: ") && sse.contains("data: [DONE]"),
        "{sse}"
    );
    assert!(sse.contains("Hello "), "{sse}");

    let tool_body = json!({
        "model": "test-model",
        "messages": [
            {"role":"user","content":"Read a.txt"},
            {"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"read","arguments":"{\"file_path\":\"a.txt\"}"}}]},
            {"role":"tool","tool_call_id":"call_1","content":"file contents here"}
        ],
        "tools": [{"type":"function","function":{"name":"read","description":"Read","parameters":{"type":"object"}}}]
    });
    let (tcode, _, tbody) = post_json(&client, &url, &tool_body, &[]).await;
    assert_eq!(tcode.as_u16(), 200, "{tbody}");
    {
        let reqs = captured.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(reqs.len(), 3);
        let last = &reqs[2];
        assert_eq!(last.tools.len(), 1);
        assert_eq!(last.tools[0].name, "read");
        assert!(last
            .messages
            .iter()
            .any(|m| m.content().starts_with('\u{2692}')));
        assert!(last
            .messages
            .iter()
            .any(|m| m.content().contains("file contents here")));
    }

    let (tstats, rows) = manager.telemetry().snapshot(RequestFilter::All, "");
    assert_eq!(tstats.completed, 3, "3 completed model calls recorded");
    assert_eq!(rows.len(), 3);
    manager.stop().await.expect("manager stop");
    assert!(!manager.status().await.running);
    manager.stop().await.expect("idempotent second stop");
    let st2 = manager
        .start(ServerSettings {
            port: 0,
            ..Default::default()
        })
        .await
        .expect("restart after stop");
    assert!(st2.running);
    manager.stop().await.expect("final stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openai_compatible_engine_receives_tool_history_on_upstream_wire() {
    // Mock upstream OpenAI server capturing raw JSON body and returning SSE chunks.
    let upstream_bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let ub = Arc::clone(&upstream_bodies);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("upstream bind");
    let up_port = listener.local_addr().expect("up addr").port();
    let up_task = tokio::spawn(async move {
        for _ in 0..1 {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let ub = Arc::clone(&ub);
            tokio::spawn(async move {
                let svc = service_fn(move |req: Request<Incoming>| {
                    let ub = Arc::clone(&ub);
                    async move {
                        let bytes = req.into_body().collect().await.expect("up body").to_bytes();
                        ub.lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push(String::from_utf8_lossy(&bytes).to_string());
                        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"wire ok\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                        Ok::<_, hyper::Error>(
                            Response::builder()
                                .header("content-type", "text/event-stream")
                                .body(Full::new(Bytes::from(sse)))
                                .expect("resp"),
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    let engine = crate::engines::OpenAiCompatibleEngine::new(
        EngineId::new("openai-upstream"),
        format!("http://127.0.0.1:{up_port}/v1"),
        "upstream-model",
    )
    .expect("openai engine");
    let engine: Arc<dyn Engine> = Arc::new(engine);
    let provider = provider_with_engine(engine, "wire-model");
    let server = start_http_server(
        ServerSettings {
            port: 0,
            ..Default::default()
        },
        provider,
        Arc::new(RequestTelemetry::new()),
    )
    .await
    .expect("proxy bind");
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", server.port());
    let body = json!({
        "model": "wire-model",
        "messages": [
            {"role":"user","content":"list"},
            {"role":"assistant","tool_calls":[{"id":"call_42","type":"function","function":{"name":"glob","arguments":"{\"pattern\":\"*.rs\"}"}}]},
            {"role":"tool","tool_call_id":"call_42","content":"lib.rs"}
        ]
    });
    let client = reqwest::Client::new();
    let (st, _, txt) = post_json(&client, &url, &body, &[]).await;
    assert_eq!(st.as_u16(), 200, "{txt}");
    assert!(txt.contains("wire ok"), "{txt}");
    {
        let up = upstream_bodies.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(up.len(), 1, "one upstream call");
        let uv: Value = serde_json::from_str(&up[0]).expect("upstream body JSON");
        let msgs = uv["messages"].as_array().expect("messages array");
        let has_tool_calls = msgs.iter().any(|m| {
            m["role"] == "assistant"
                && m["tool_calls"][0]["id"] == "call_42"
                && m["tool_calls"][0]["function"]["name"] == "glob"
        });
        let has_tool_result = msgs.iter().any(|m| {
            m["role"] == "tool" && m["tool_call_id"] == "call_42" && m["content"] == "lib.rs"
        });
        assert!(
            has_tool_calls,
            "assistant tool_calls on upstream wire: {uv}"
        );
        assert!(
            has_tool_result,
            "role tool tool_call_id on upstream wire: {uv}"
        );
    }
    server.stop().await.expect("server stop");
    up_task.abort();
    let _ = up_task.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn responses_and_anthropic_endpoints_and_count_tokens() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let server = start_http_server(
        ServerSettings {
            port: 0,
            ..Default::default()
        },
        default_provider(captured),
        Arc::new(RequestTelemetry::new()),
    )
    .await
    .expect("bind");
    let base = format!("http://127.0.0.1:{}", server.port());
    let client = reqwest::Client::new();

    let rbody = json!({"model":"test-model","input":"Say hi","stream":false});
    let (st, _, txt) = post_json(&client, &format!("{base}/v1/responses"), &rbody, &[]).await;
    assert_eq!(st.as_u16(), 200, "{txt}");
    let rv: Value = serde_json::from_str(&txt).expect("resp json");
    assert_eq!(rv["object"], "response");
    assert_eq!(rv["status"], "completed");

    let rstream = json!({"model":"test-model","input":"Say hi","stream":true});
    let (st, _, rsse) = post_json(&client, &format!("{base}/v1/responses"), &rstream, &[]).await;
    assert_eq!(st.as_u16(), 200);
    assert!(
        rsse.contains("event: response.created") && rsse.contains("event: response.completed"),
        "{rsse}"
    );

    let abody =
        json!({"model":"test-model","max_tokens":64,"messages":[{"role":"user","content":"Hi"}]});
    let (st, _, atxt) = post_json(&client, &format!("{base}/v1/messages"), &abody, &[]).await;
    assert_eq!(st.as_u16(), 200, "{atxt}");
    let av: Value = serde_json::from_str(&atxt).expect("anth json");
    assert_eq!(av["type"], "message");
    assert_eq!(av["stop_reason"], "end_turn");
    assert!(av["usage"].get("prompt_tokens").is_none());

    let astream = json!({"model":"test-model","max_tokens":64,"stream":true,"messages":[{"role":"user","content":"Hi"}]});
    let (st, _, asse) = post_json(&client, &format!("{base}/v1/messages"), &astream, &[]).await;
    assert_eq!(st.as_u16(), 200);
    assert!(
        asse.contains("event: message_start") && asse.contains("event: message_stop"),
        "{asse}"
    );
    assert!(asse.contains("event: content_block_delta"), "{asse}");

    let ct = json!({"model":"test-model","messages":[{"role":"user","content":"abcdefgh"}]});
    let (st, _, ctxt) = post_json(
        &client,
        &format!("{base}/v1/messages/count_tokens"),
        &ct,
        &[],
    )
    .await;
    assert_eq!(st.as_u16(), 200, "{ctxt}");
    let cv: Value = serde_json::from_str(&ctxt).expect("ct json");
    assert_eq!(cv["input_tokens"].as_u64(), Some(2));

    server.stop().await.expect("stop");
}

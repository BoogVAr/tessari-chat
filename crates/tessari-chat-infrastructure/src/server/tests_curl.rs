//! Live curl snippet execution and anti-buffering SSE streaming proofs.

use std::sync::Arc;

use futures::stream::{self, BoxStream};
use futures::StreamExt;
use serde_json::{json, Value};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::EngineId;

use super::http::start_http_server;
use super::{
    curl_anthropic, curl_chat_completions, curl_responses, LoadedModel, ModelProvider,
    RequestTelemetry, ServerSettings,
};

fn run_snippet(script: &str) -> String {
    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .output()
        .expect("sh executes snippet");
    assert!(
        out.status.success(),
        "snippet failed: {script}\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8 curl output")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_three_curl_snippets_execute_against_running_server() {
    let keyed = start_http_server(
        ServerSettings {
            port: 0,
            api_key: "curl-secret-key".to_string(),
            ..Default::default()
        },
        super::tests_http::default_provider(std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))),
        Arc::new(RequestTelemetry::new()),
    )
    .await
    .expect("bind keyed server");
    let bare = format!("http://127.0.0.1:{}", keyed.port());

    let c1 = curl_chat_completions(&bare, "/v1", "test-model", Some("curl-secret-key"));
    let out1 = tokio::task::spawn_blocking(move || run_snippet(&c1))
        .await
        .expect("join c1");
    let v1: Value = serde_json::from_str(&out1).expect("chat curl JSON");
    assert_eq!(
        v1["choices"][0]["message"]["content"], "Hello world",
        "{out1}"
    );

    let c2 = curl_responses(&bare, "/v1", "test-model", Some("curl-secret-key"));
    let out2 = tokio::task::spawn_blocking(move || run_snippet(&c2))
        .await
        .expect("join c2");
    let v2: Value = serde_json::from_str(&out2).expect("responses curl JSON");
    assert_eq!(v2["object"], "response", "{out2}");

    let c3 = curl_anthropic(&bare, "/v1", "test-model", Some("curl-secret-key"));
    let out3 = tokio::task::spawn_blocking(move || run_snippet(&c3))
        .await
        .expect("join c3");
    let v3: Value = serde_json::from_str(&out3).expect("anthropic curl JSON");
    assert_eq!(v3["type"], "message", "{out3}");
    assert_eq!(v3["stop_reason"], "end_turn");

    keyed.stop().await.expect("stop keyed");
}

struct TwoStepEngine {
    gate: Arc<tokio::sync::Notify>,
}

impl Engine for TwoStepEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        let gate = Arc::clone(&self.gate);
        let first = stream::once(async {
            Ok(EngineEvent::Token {
                delta: "first-token".to_string(),
            })
        });
        let second = stream::once(async move {
            gate.notified().await;
            Ok(EngineEvent::Token {
                delta: "second-token".to_string(),
            })
        });
        let done = stream::once(async { Ok(EngineEvent::Done) });
        Box::pin(first.chain(second).chain(done))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sse_streams_first_token_before_upstream_produces_second() {
    let gate = Arc::new(tokio::sync::Notify::new());
    let gate_for_provider = Arc::clone(&gate);
    let provider: Arc<dyn ModelProvider> = Arc::new(move || {
        let gate = Arc::clone(&gate_for_provider);
        async move {
            Some(LoadedModel {
                engine: Arc::new(TwoStepEngine { gate }),
                engine_id: EngineId::new("fake"),
                label: "stream-test".to_string(),
                context_window: None,
            })
        }
    });
    let server = start_http_server(
        ServerSettings {
            port: 0,
            ..Default::default()
        },
        provider,
        Arc::new(RequestTelemetry::new()),
    )
    .await
    .expect("bind stream server");
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", server.port());
    let client = reqwest::Client::new();
    let resp = client
        .post(url)
        .json(&json!({"model":"stream-test","stream":true,"messages":[{"role":"user","content":"hi"}]}))
        .send()
        .await
        .expect("send streaming req");
    assert!(resp.status().is_success());

    let mut bytes_stream = resp.bytes_stream();
    // First chunk must arrive BEFORE we release gate for second token (anti-buffering proof).
    let first_chunk = tokio::time::timeout(std::time::Duration::from_secs(5), bytes_stream.next())
        .await
        .expect("first chunk arrives promptly")
        .expect("stream non-empty")
        .expect("chunk bytes");
    let first_text = String::from_utf8_lossy(&first_chunk);
    assert!(
        first_text.contains("first-token") && !first_text.contains("second-token"),
        "first chunk only has token 1: {first_text}"
    );
    gate.notify_waiters();
    let mut rest = String::new();
    while let Some(Ok(chunk)) =
        tokio::time::timeout(std::time::Duration::from_secs(5), bytes_stream.next())
            .await
            .expect("rest chunks timely")
    {
        rest.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(
        rest.contains("second-token") && rest.contains("[DONE]"),
        "{rest}"
    );
    server.stop().await.expect("stop");
}

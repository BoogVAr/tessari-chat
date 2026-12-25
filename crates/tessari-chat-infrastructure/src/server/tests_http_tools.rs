//! Tool-calling round-trip HTTP test for OpenAI and Anthropic clients.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tessari_chat_core::engines::EngineEvent;

use super::http::start_http_server;
use super::tests_http::{post_json, provider_with_engine, FakeEngine};
use super::{RequestTelemetry, ServerSettings};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn engine_tool_calls_roundtrip_to_openai_and_anthropic_http_clients() {
    let events = vec![
        EngineEvent::ToolCall {
            id: "toolu_77".to_string(),
            name: "bash".to_string(),
            arguments: "{\"command\":\"ls -la\"}".to_string(),
        },
        EngineEvent::Usage {
            prompt_tokens: 9,
            completion_tokens: 6,
            reasoning_tokens: 0,
        },
        EngineEvent::FinishReason {
            reason: "tool_calls".to_string(),
        },
        EngineEvent::Done,
    ];
    let engine = Arc::new(FakeEngine {
        events,
        captured: Arc::new(Mutex::new(Vec::new())),
    });
    let provider = provider_with_engine(engine, "tool-model");
    let server = start_http_server(
        ServerSettings {
            port: 0,
            ..Default::default()
        },
        provider,
        Arc::new(RequestTelemetry::new()),
    )
    .await
    .expect("bind tool server");
    let base = format!("http://127.0.0.1:{}", server.port());
    let client = reqwest::Client::new();

    let obody = json!({"model":"tool-model","stream":false,"messages":[{"role":"user","content":"run ls"}]});
    let (st, _, txt) =
        post_json(&client, &format!("{base}/v1/chat/completions"), &obody, &[]).await;
    assert_eq!(st.as_u16(), 200, "{txt}");
    let ov: Value = serde_json::from_str(&txt).expect("openai tool json");
    assert_eq!(ov["choices"][0]["finish_reason"], "tool_calls");
    assert_eq!(
        ov["choices"][0]["message"]["tool_calls"][0]["id"],
        "toolu_77"
    );
    assert_eq!(
        ov["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
        "bash"
    );
    assert_eq!(
        ov["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"],
        "{\"command\":\"ls -la\"}"
    );

    let osse =
        json!({"model":"tool-model","stream":true,"messages":[{"role":"user","content":"run ls"}]});
    let (st, _, stxt) =
        post_json(&client, &format!("{base}/v1/chat/completions"), &osse, &[]).await;
    assert_eq!(st.as_u16(), 200);
    assert!(
        stxt.contains("\"tool_calls\"") && stxt.contains("bash") && stxt.contains("[DONE]"),
        "{stxt}"
    );

    let abody = json!({"model":"tool-model","max_tokens":128,"stream":false,"messages":[{"role":"user","content":"run ls"}]});
    let (st, _, atxt) = post_json(&client, &format!("{base}/v1/messages"), &abody, &[]).await;
    assert_eq!(st.as_u16(), 200, "{atxt}");
    let av: Value = serde_json::from_str(&atxt).expect("anth tool json");
    assert_eq!(av["stop_reason"], "tool_use");
    let tu = av["content"]
        .as_array()
        .expect("blocks")
        .iter()
        .find(|b| b["type"] == "tool_use")
        .expect("tool_use block");
    assert_eq!(tu["id"], "toolu_77");
    assert_eq!(tu["name"], "bash");
    assert_eq!(tu["input"]["command"], "ls -la");
    assert_eq!(av["usage"]["input_tokens"], 9);
    assert_eq!(av["usage"]["output_tokens"], 6);

    server.stop().await.expect("stop tool server");
}

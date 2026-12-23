//! Embedded smoke: starts a managed llama-server with a memory placement
//! policy and streams one completion through it.
//! Usage: cargo run -p tessari-chat-infrastructure --example embedded_smoke -- <llama-server> <model.gguf> [port]

use futures::StreamExt;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent, MemoryPlacement};
use tessari_chat_infrastructure::engines::LlamaCppEngine;
use tessari_chat_types::{ChatId, EngineId, MessageId};

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let binary = args.get(1).cloned().expect("llama-server path");
    let model = args.get(2).cloned().expect("model path");
    let port: u16 = args
        .get(3)
        .and_then(|value| value.parse().ok())
        .unwrap_or(47931);

    let engine = LlamaCppEngine::new(EngineId::new("embedded"), binary, model.clone(), port)
        .expect("engine")
        .with_placement(MemoryPlacement::balanced());
    eprintln!("[embedded] starting llama-server for {model} on 127.0.0.1:{port} ...");
    engine.start().await.expect("server start");
    eprintln!("[embedded] server ready");

    let message = ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        Role::User,
        "List three colors as one comma-separated line, nothing else.",
        std::time::SystemTime::now(),
    )
    .expect("message");
    let request = ChatRequest::new(
        ChatId::new(),
        EngineId::new("embedded"),
        vec![message],
        model.clone(),
    )
    .expect("request");

    let start = std::time::Instant::now();
    let mut tokens: u64 = 0;
    let mut text = String::new();
    let mut stream = engine.stream_chat(request);
    while let Some(event) = stream.next().await {
        match event {
            Ok(EngineEvent::Token { delta }) => {
                tokens += 1;
                text.push_str(&delta);
                print!("{delta}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
            Ok(EngineEvent::Reasoning { delta }) => eprintln!("[reasoning] {delta}"),
            Ok(EngineEvent::Usage {
                completion_tokens, ..
            }) => {
                eprintln!("\n[usage] completion_tokens={completion_tokens}");
            }
            Ok(EngineEvent::ToolCall { name, .. }) => {
                println!("\n[tool call: {name}]");
            }
            Ok(EngineEvent::Done) => break,
            Err(error) => {
                eprintln!("\n[error] {error}");
                break;
            }
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    eprintln!(
        "\n[embedded ok] model={model} tokens={tokens} elapsed={elapsed:.2}s tok/s={:.1}",
        tokens as f64 / elapsed.max(0.001)
    );
    engine.stop().await;
}

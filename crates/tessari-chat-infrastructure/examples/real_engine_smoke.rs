//! Real-engine smoke: streams one short completion through an engine adapter.
//! Usage: cargo run -p tessari-chat-infrastructure --example real_engine_smoke -- openai <base_url> <model>

use futures::StreamExt;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine};
use tessari_chat_infrastructure::engines::OpenAiCompatibleEngine;
use tessari_chat_types::{ChatId, EngineId, MessageId};

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let base_url = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| "http://127.0.0.1:47831/v1".into());
    let model = args
        .get(3)
        .cloned()
        .unwrap_or_else(|| "qwen4-35b-a3b-compact".into());

    let engine =
        OpenAiCompatibleEngine::new(EngineId::new("smoke"), base_url.clone(), model.clone())
            .expect("engine config");
    let message = ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        Role::User,
        "Reply with exactly one word: ready",
        std::time::SystemTime::now(),
    )
    .expect("message");
    let request = ChatRequest::new(
        ChatId::new(),
        EngineId::new("smoke"),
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
            Ok(tessari_chat_core::engines::EngineEvent::Token { delta }) => {
                tokens += 1;
                text.push_str(&delta);
                print!("{delta}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
            Ok(tessari_chat_core::engines::EngineEvent::Reasoning { delta }) => {
                eprintln!("[reasoning] {delta}")
            }
            Ok(tessari_chat_core::engines::EngineEvent::Usage {
                completion_tokens, ..
            }) => {
                eprintln!("\n[usage] completion_tokens={completion_tokens}");
            }
            Ok(tessari_chat_core::engines::EngineEvent::ToolCall { name, .. }) => {
                println!("\n[tool call: {name}]");
            }
            Ok(tessari_chat_core::engines::EngineEvent::Done) => break,
            Err(error) => {
                eprintln!("\n[error] {error}");
                std::process::exit(1);
            }
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    eprintln!(
        "\n[smoke ok] model={model} base={base_url} tokens={tokens} elapsed={elapsed:.2}s tok/s={:.1}",
        tokens as f64 / elapsed.max(0.001)
    );
    if text.trim().is_empty() {
        std::process::exit(2);
    }
}

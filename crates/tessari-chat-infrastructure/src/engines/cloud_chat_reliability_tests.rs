//! W1 TDD RED tests: cloud chat timeout policy and redacted transport cause chain.

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use futures::StreamExt;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine};
use tessari_chat_types::{ChatId, EngineId, MessageId};
use tokio::io::AsyncReadExt;

use super::cloud_chat_common::{
    chat_connect_timeout_secs, chat_read_timeout_secs, chat_total_timeout_secs,
    transport_error_chain,
};
use super::cloud_openai::CloudOpenAiEngine;

const KEY: &str = "w1-secret-key-123456";

struct OuterErr(io::Error);

impl std::fmt::Display for OuterErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "error sending request")
    }
}

impl std::fmt::Debug for OuterErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OuterErr({:?})", self.0)
    }
}

impl std::error::Error for OuterErr {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

#[test]
fn w1ux_cloud_client_policy_has_no_total_deadline_and_read_timeout() {
    assert_eq!(
        chat_total_timeout_secs(),
        None,
        "total request timeout must be disabled so long reasoning streams are not killed at 300s"
    );
    assert!(
        chat_connect_timeout_secs() >= 20,
        "connect timeout too tight for reconnect after tool rounds: {}",
        chat_connect_timeout_secs()
    );
    let rt = chat_read_timeout_secs().expect("read timeout must be configured for stalled sockets");
    assert!(rt >= 120, "read timeout too small: {rt}");
}

#[test]
fn w1ux_transport_error_chain_walks_sources() {
    let inner = io::Error::new(
        io::ErrorKind::TimedOut,
        "tcp connect error: operation timed out",
    );
    let outer = OuterErr(inner);
    let text = transport_error_chain(&outer);
    assert!(
        text.contains("operation timed out"),
        "source chain cause missing from error text: {text}"
    );
    assert!(
        text.contains("error sending request"),
        "outer context lost: {text}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn w1ux_loopback_socket_drop_reports_cause_after_url_and_redacts_key() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback listener");
    let port = listener.local_addr().expect("local addr").port();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let mut total = 0usize;
        loop {
            let n = tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(0);
            if n == 0 {
                break;
            }
            total = total.saturating_add(n);
            let slice = &buf[..n];
            if slice.windows(4).any(|w| w == b"\r\n\r\n") || total >= 4096 {
                break;
            }
        }
        drop(sock);
    });

    let base = format!("http://127.0.0.1:{port}/v1");
    let engine = CloudOpenAiEngine::new(
        EngineId::new("cloud-w1"),
        base.clone(),
        "k3.2-flash".to_string(),
        KEY.to_string(),
        BTreeMap::new(),
        &[],
    )
    .expect("engine ctor");
    let msg = ChatMessage::new(
        MessageId::new(),
        ChatId::new(),
        Role::User,
        "hello".to_string(),
        std::time::SystemTime::now(),
    )
    .expect("msg");
    let req = ChatRequest::new(
        ChatId::new(),
        EngineId::new("cloud-w1"),
        vec![msg],
        "k3.2-flash".to_string(),
    )
    .expect("req");
    let fut = async {
        let mut stream = engine.stream_chat(req);
        while let Some(item) = stream.next().await {
            if let Err(e) = item {
                return format!("{e}");
            }
        }
        panic!("expected error event on dropped socket");
    };
    let text = tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .expect("stream error within 10s");
    server.await.expect("server task");
    assert!(!text.contains(KEY), "api key leaked in error: {text}");
    assert!(
        text.contains("/chat/completions):"),
        "expected source-cause segment after url (expected `<url>): <cause>`), got: {text}"
    );
}

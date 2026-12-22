//! Composition root of tessari-chat.

#[tokio::main(flavor = "multi_thread")]
async fn main() -> tessari_chat_app::Result<()> {
    // Composition order (infrastructure): tracing -> config -> infrastructure
    // -> storage builder -> context -> runtime/servers -> graceful shutdown.
    Ok(())
}

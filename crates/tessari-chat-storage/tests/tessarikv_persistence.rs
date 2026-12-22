//! Durable-store contract: chats and messages survive close and reopen.

use tessari_chat_core::chats::Role;
use tessari_chat_storage::Storage;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "tessari-chat-storage-test-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_survive_reopen() {
    let dir = temp_dir("reopen");
    let chat_id = {
        let storage = Storage::open_tessarikv(&dir).await.unwrap();
        let chats = storage.chats();
        let chat = chats.create_chat(None).await.unwrap();
        chats
            .append_message(chat.id(), Role::User, "persist me")
            .await
            .unwrap();
        chat.id()
    };

    let storage = Storage::open_tessarikv(&dir).await.unwrap();
    let chat = storage.chats().get_chat(chat_id).await.unwrap();
    assert_eq!(chat.messages().len(), 1);
    assert_eq!(chat.messages()[0].content(), "persist me");
    assert_eq!(chat.title(), "persist me");

    let _ = std::fs::remove_dir_all(&dir);
}

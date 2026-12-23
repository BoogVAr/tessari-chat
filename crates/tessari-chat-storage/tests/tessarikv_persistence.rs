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
        let chat = chats.create_chat(None, None).await.unwrap();
        chats
            .append_message(chat.id(), Role::User, "persist me", Vec::new())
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

#[tokio::test(flavor = "multi_thread")]
async fn projects_and_membership_survive_reopen() {
    let dir = temp_dir("projects");
    let (chat_id, project_id) = {
        let storage = Storage::open_tessarikv(&dir).await.unwrap();
        let chats = storage.chats();
        let project = chats
            .create_project(Some("Work".to_string()))
            .await
            .unwrap();
        let chat = chats.create_chat(None, Some(project.id())).await.unwrap();
        (chat.id(), project.id())
    };

    let storage = Storage::open_tessarikv(&dir).await.unwrap();
    let chats = storage.chats();
    let projects = chats.list_projects().await.unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name(), "Work");
    assert_eq!(projects[0].id(), project_id);
    let chat = chats.get_chat(chat_id).await.unwrap();
    assert_eq!(chat.project_id(), Some(project_id));

    let _ = std::fs::remove_dir_all(&dir);
}

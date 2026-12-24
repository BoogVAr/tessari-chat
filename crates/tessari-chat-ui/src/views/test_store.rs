//! Minimal fake `ChatStore` for headless GPUI view tests (`#[cfg(test)]` only).

use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use futures::stream::BoxStream;
use futures::StreamExt;
use tessari_chat_core::chats::{Chat, ChatMessage, ChatProject, Role};

use super::models::{Accelerators, LoadPreset, ModelListItem};
use super::root::{ChatStore, DownloadEvent, StreamEvent};
use crate::{
    AppSettings, CatalogFileInfo, ComposerEffort, ComposerMode, EngineItem, ModelLoadSettings,
    ModelSearchItem, SkillItem,
};
use tessari_chat_types::{ChatId, ProjectId};

#[derive(Default)]
pub(crate) struct FakeStore {
    pub(crate) chats: Vec<Chat>,
    pub(crate) skills: Vec<SkillItem>,
    pub(crate) compact_calls: Arc<Mutex<Vec<ChatId>>>,
    pub(crate) injected_skills: Arc<Mutex<Vec<String>>>,
    pub(crate) resolved_questions: Arc<Mutex<Vec<Vec<crate::UserQuestionAnswer>>>>,
}

impl FakeStore {
    pub(crate) fn with_chat_and_skills(chat: Chat, skills: Vec<SkillItem>) -> Self {
        Self {
            chats: vec![chat],
            skills,
            compact_calls: Arc::new(Mutex::new(Vec::new())),
            injected_skills: Arc::new(Mutex::new(Vec::new())),
            resolved_questions: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

fn skill(name: &str, description: &str) -> SkillItem {
    SkillItem {
        id: format!("system:{name}"),
        name: name.to_string(),
        description: description.to_string(),
        source: "system".to_string(),
        path: format!("/tmp/fake-skills/{name}"),
    }
}

pub(crate) fn sample_skills() -> Vec<SkillItem> {
    vec![
        skill("rust-dev", "Rust development skill"),
        skill("review", "Review code changes carefully"),
        skill("deploy", "Deploy release artifacts"),
    ]
}

pub(crate) fn sample_chat(message_count: usize) -> Chat {
    let chat_id = ChatId::new();
    let now = SystemTime::now();
    let messages = (0..message_count)
        .map(|i| {
            ChatMessage::new(
                tessari_chat_types::MessageId::new(),
                chat_id,
                Role::Assistant,
                format!(
                    "Message {i}: {}",
                    "assistant reply text with several words to wrap into lines ".repeat(4)
                ),
                now,
            )
            .expect("valid test chat message")
        })
        .collect();
    Chat::from_parts(
        chat_id,
        "Fake chat".to_string(),
        now,
        now,
        messages,
        None,
        None,
    )
}

#[async_trait::async_trait]
impl ChatStore for FakeStore {
    async fn load_chats(&self) -> Result<Vec<Chat>, String> {
        Ok(self.chats.clone())
    }
    async fn create_chat(&self, project_id: Option<ProjectId>) -> Result<Chat, String> {
        Ok(Chat::from_parts(
            ChatId::new(),
            "New chat".to_string(),
            SystemTime::now(),
            SystemTime::now(),
            Vec::new(),
            project_id,
            None,
        ))
    }
    async fn rename_chat(&self, chat_id: ChatId, title: String) -> Result<Chat, String> {
        let _ = title;
        Ok(self
            .chats
            .first()
            .cloned()
            .unwrap_or_else(|| Chat::new(chat_id, SystemTime::now())))
    }
    async fn load_projects(&self) -> Result<Vec<ChatProject>, String> {
        Ok(Vec::new())
    }
    async fn create_project(&self, name: String) -> Result<ChatProject, String> {
        let _ = name;
        Err("not used in tests".to_string())
    }
    async fn rename_project(
        &self,
        project_id: ProjectId,
        name: String,
    ) -> Result<ChatProject, String> {
        let _ = (project_id, name);
        Err("not used in tests".to_string())
    }
    async fn delete_project(&self, project_id: ProjectId) -> Result<(), String> {
        let _ = project_id;
        Ok(())
    }
    async fn search_catalog(&self, query: &str) -> Result<Vec<ModelSearchItem>, String> {
        let _ = query;
        Ok(Vec::new())
    }
    async fn catalog_files(&self, repo_id: &str) -> Result<Vec<CatalogFileInfo>, String> {
        let _ = repo_id;
        Ok(Vec::new())
    }
    fn download_model(
        &self,
        repo_id: &str,
        file: String,
    ) -> BoxStream<'static, Result<DownloadEvent, String>> {
        let _ = (repo_id, file);
        futures::stream::empty().boxed()
    }
    fn cancel_reply(&self) {}
    async fn resolve_user_question(&self, answers: Vec<crate::UserQuestionAnswer>) {
        if let Ok(mut list) = self.resolved_questions.lock() {
            list.push(answers);
        }
    }
    async fn resolve_tool_approval(&self, allowed: bool) {
        let _ = allowed;
    }
    fn always_allow_tool(&self, name: &str) {
        let _ = name;
    }
    async fn load_skills(&self) -> Result<Vec<SkillItem>, String> {
        Ok(self.skills.clone())
    }
    async fn refresh_skills(&self) -> Result<Vec<SkillItem>, String> {
        Ok(self.skills.clone())
    }
    async fn import_skill(&self, file: String) -> Result<Vec<SkillItem>, String> {
        let _ = file;
        Ok(self.skills.clone())
    }
    async fn register_custom_skill(&self, folder: String) -> Result<Vec<SkillItem>, String> {
        let _ = folder;
        Ok(self.skills.clone())
    }
    async fn load_engines(&self) -> Result<Vec<EngineItem>, String> {
        Ok(Vec::new())
    }
    async fn load_app_settings(&self) -> AppSettings {
        AppSettings::default()
    }
    async fn save_app_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let _ = settings;
        Ok(())
    }
    async fn list_engine_releases(&self) -> Result<Vec<(String, u64)>, String> {
        Ok(Vec::new())
    }
    async fn install_engine(&self, tag: String) -> Result<Vec<EngineItem>, String> {
        let _ = tag;
        Ok(Vec::new())
    }
    async fn remove_engine(&self, id: String) -> Result<Vec<EngineItem>, String> {
        let _ = id;
        Ok(Vec::new())
    }
    async fn install_provider_engine(&self, id: String) -> Result<Vec<EngineItem>, String> {
        let _ = id;
        Ok(Vec::new())
    }
    async fn provider_latest_tag(&self, id: String) -> Result<String, String> {
        let _ = id;
        Ok(String::new())
    }
    async fn install_mlx(&self) -> Result<Vec<EngineItem>, String> {
        Ok(Vec::new())
    }
    async fn ollama_status(&self) -> Result<(bool, bool, Vec<String>), String> {
        Ok((false, false, Vec::new()))
    }
    async fn strata_status(&self) -> Result<(bool, String, String, usize), String> {
        Ok((false, String::new(), String::new(), 0))
    }
    async fn start_ollama(&self) -> Result<(bool, Vec<String>), String> {
        Ok((false, Vec::new()))
    }
    async fn connect_ollama(&self) -> Result<String, String> {
        Ok(String::new())
    }
    async fn event_log(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    async fn save_remote_engine(
        &self,
        id: String,
        url: String,
        model: String,
    ) -> Result<Vec<EngineItem>, String> {
        let _ = (id, url, model);
        Ok(Vec::new())
    }
    async fn connect_remote_engine(&self, id: String) -> Result<String, String> {
        let _ = id;
        Ok(String::new())
    }
    async fn load_model_settings(&self, path: String) -> Result<Option<ModelLoadSettings>, String> {
        let _ = path;
        Ok(None)
    }
    async fn save_model_settings(
        &self,
        path: String,
        settings: ModelLoadSettings,
    ) -> Result<(), String> {
        let _ = (path, settings);
        Ok(())
    }
    async fn append_user_message(
        &self,
        chat_id: ChatId,
        content: String,
        attachments: Vec<String>,
    ) -> Result<Chat, String> {
        let _ = (content, attachments);
        Ok(Chat::new(chat_id, SystemTime::now()))
    }
    async fn set_chat_working_dir(
        &self,
        chat_id: ChatId,
        working_dir: String,
    ) -> Result<Chat, String> {
        let _ = working_dir;
        Ok(Chat::new(chat_id, SystemTime::now()))
    }
    async fn engine_label(&self) -> String {
        "Fake engine".to_string()
    }
    async fn context_window(&self) -> Option<u64> {
        None
    }
    async fn discover_models(&self) -> Result<Vec<ModelListItem>, String> {
        Ok(Vec::new())
    }
    async fn delete_model(&self, path: String) -> Result<(), String> {
        let _ = path;
        Ok(())
    }
    async fn load_model(
        &self,
        path: String,
        preset: LoadPreset,
        context_tokens: u64,
        accelerators: Accelerators,
    ) -> Result<String, String> {
        let _ = (path, preset, context_tokens, accelerators);
        Ok("Fake engine".to_string())
    }
    async fn unload_model(&self) -> Result<(), String> {
        Ok(())
    }
    async fn delete_chat(&self, chat_id: ChatId) -> Result<(), String> {
        let _ = chat_id;
        Ok(())
    }
    async fn compact_chat(&self, chat_id: ChatId) -> Result<bool, String> {
        if let Ok(mut calls) = self.compact_calls.lock() {
            calls.push(chat_id);
        }
        Ok(true)
    }
    fn stream_reply(
        &self,
        chat_id: ChatId,
        content: String,
        attachments: Vec<String>,
        mode: ComposerMode,
        effort: ComposerEffort,
        skill: Option<(String, String)>,
    ) -> BoxStream<'static, Result<StreamEvent, String>> {
        let _ = (chat_id, content, attachments, mode, effort, skill);
        futures::stream::empty().boxed()
    }
    async fn skill_markdown(&self, name: String) -> Result<(String, String), String> {
        Ok((name, "# Skill instructions\n".to_string()))
    }
    async fn inject_skill(
        &self,
        chat_id: ChatId,
        name: String,
        content: String,
    ) -> Result<Chat, String> {
        let _ = content;
        if let Ok(mut list) = self.injected_skills.lock() {
            list.push(name);
        }
        Ok(self
            .chats
            .first()
            .cloned()
            .unwrap_or_else(|| Chat::new(chat_id, SystemTime::now())))
    }
}

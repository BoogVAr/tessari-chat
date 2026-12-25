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

type McpDisMap = std::collections::BTreeMap<String, std::collections::BTreeSet<String>>;

#[derive(Default)]
pub(crate) struct FakeStore {
    pub(crate) chats: Vec<Chat>,
    pub(crate) skills: Vec<SkillItem>,
    pub(crate) compact_calls: Arc<Mutex<Vec<ChatId>>>,
    pub(crate) injected_skills: Arc<Mutex<Vec<String>>>,
    pub(crate) skill_md_calls: Arc<Mutex<Vec<String>>>,
    pub(crate) skill_toggles: Arc<Mutex<Vec<(String, bool)>>>,
    pub(crate) resolved_questions: Arc<Mutex<Vec<Vec<crate::UserQuestionAnswer>>>>,
    pub(crate) mcp_rows: Mutex<Vec<crate::mcp_state::McpServerRowData>>,
    pub(crate) mcp_deleted_ids: Mutex<Vec<String>>,
    pub(crate) mcp_test_calls: Mutex<Vec<crate::mcp_state::McpTestTarget>>,
    pub(crate) append_user_calls: Arc<Mutex<Vec<String>>>,
    pub(crate) stream_reply_count: Arc<Mutex<usize>>,
    pub(crate) mcp_saved_forms: Mutex<Vec<crate::mcp_state::McpFormDraft>>,
    pub(crate) mcp_cached_tool_map: Mutex<std::collections::BTreeMap<String, Vec<String>>>,
    pub(crate) mcp_tool_disabled_map:
        Mutex<std::collections::BTreeMap<String, std::collections::BTreeSet<String>>>,
    pub(crate) app_settings: Mutex<AppSettings>,
    pub(crate) cloud: super::fake_cloud_store::FakeCloudStore,
}

pub(crate) use super::fake_store_fixtures::sample_skills;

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
    async fn resolve_tool_approval(&self, allowed: bool, remember_for_chat: bool) {
        let _ = (allowed, remember_for_chat);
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
    async fn set_skill_enabled(&self, id: String, enabled: bool) -> Result<Vec<SkillItem>, String> {
        self.toggle_skill_for_test(&id, enabled)
    }
    async fn load_engines(&self) -> Result<Vec<EngineItem>, String> {
        Ok(Vec::new())
    }
    async fn load_app_settings(&self) -> AppSettings {
        let g = self.app_settings.lock();
        g.map(|v| v.clone()).unwrap_or_default()
    }
    async fn save_app_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let g = self.app_settings.lock();
        g.map(|mut v| *v = settings.clone())
            .map_err(|_| "lock".into())
    }
    async fn models_dir_apply(&self, candidate: String) -> Result<String, String> {
        let n = tessari_chat_constants::models_dir::validate_models_dir_input(&candidate)?;
        if std::path::Path::new(&n).is_file() {
            return Err(format!("Models folder is not a directory: {n}"));
        }
        let mut next = self.load_app_settings().await;
        next.models_dir = n.clone();
        self.save_app_settings(&next).await.map(|_| n)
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
        let _ = attachments;
        if let Ok(mut list) = self.append_user_calls.lock() {
            list.push(content);
        }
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
        if let Ok(mut n) = self.stream_reply_count.lock() {
            *n += 1;
        }
        futures::stream::empty().boxed()
    }
    async fn skill_markdown(&self, name: String) -> Result<(String, String), String> {
        let _ = self.skill_md_calls.lock().map(|mut l| l.push(name.clone()));
        Ok((name, "# Skill instructions\n".to_string()))
    }
    async fn mcp_list(&self) -> Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        Ok(self.mcp_rows.lock().map(|r| r.clone()).unwrap_or_default())
    }
    async fn mcp_save(
        &self,
        form: crate::mcp_state::McpFormDraft,
    ) -> Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        if let Ok(mut s) = self.mcp_saved_forms.lock() {
            s.push(form.clone());
        }
        if form.name.trim().is_empty() {
            return Err("mcp_servers.name: name must be non-empty".to_string());
        }
        if let Ok(mut rows) = self.mcp_rows.lock() {
            let mut row = crate::mcp_state::McpServerRowData {
                id: form
                    .editing_id
                    .clone()
                    .unwrap_or_else(|| format!("fake-{}", rows.len() + 1)),
                name: form.name.clone(),
                transport: form.transport,
                command: if form.command.is_empty() {
                    None
                } else {
                    Some(form.command.clone())
                },
                enabled: form.enabled,
                auth_mode: form.auth_mode,
                ..Default::default()
            };
            if let Some(existing) = rows.iter_mut().find(|r| r.id == row.id) {
                row.id = existing.id.clone();
                *existing = row;
            } else {
                rows.push(row);
            }
            return Ok(rows.clone());
        }
        Err("lock poisoned".to_string())
    }
    async fn mcp_delete(
        &self,
        server_id: String,
    ) -> Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        if let Ok(mut del) = self.mcp_deleted_ids.lock() {
            del.push(server_id.clone());
        }
        if let Ok(mut rows) = self.mcp_rows.lock() {
            rows.retain(|r| r.id != server_id);
            return Ok(rows.clone());
        }
        Err("lock poisoned".to_string())
    }
    async fn mcp_import_json(
        &self,
        text: String,
    ) -> Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        if !text.contains("mcpServers") {
            return Err("mcpServers: expected object map of MCP server entries".to_string());
        }
        self.mcp_list().await
    }
    async fn mcp_set_enabled(
        &self,
        server_id: String,
        enabled: bool,
    ) -> Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        if let Ok(mut rows) = self.mcp_rows.lock() {
            for r in rows.iter_mut() {
                if r.id == server_id {
                    r.enabled = enabled;
                    r.status_label = if enabled { "Connected" } else { "Disabled" }.to_string();
                    r.status_line = if enabled {
                        "Connected (2 tools, 5 ms)".to_string()
                    } else {
                        "Disabled".to_string()
                    };
                }
            }
            return Ok(rows.clone());
        }
        Err("lock poisoned".to_string())
    }
    async fn mcp_cached_tool_names(&self, server_id: String) -> Result<Vec<String>, String> {
        let g = self.mcp_cached_tool_map.lock();
        Ok(g.ok()
            .and_then(|m| m.get(&server_id).cloned())
            .unwrap_or_default())
    }
    async fn mcp_disabled_tools_map(&self) -> Result<McpDisMap, String> {
        let g = self.mcp_tool_disabled_map.lock();
        Ok(g.map(|m| m.clone()).unwrap_or_default())
    }
    async fn mcp_set_tool_enabled(
        &self,
        server_id: String,
        tool_name: String,
        enabled: bool,
    ) -> Result<McpDisMap, String> {
        if let Ok(mut m) = self.mcp_tool_disabled_map.lock() {
            let mut set = m.remove(&server_id).unwrap_or_default();
            if enabled {
                set.remove(&tool_name);
            } else {
                set.insert(tool_name);
            }
            if !set.is_empty() {
                m.insert(server_id, set);
            }
        }
        let g = self.mcp_tool_disabled_map.lock();
        Ok(g.map(|m| m.clone()).unwrap_or_default())
    }
    async fn mcp_test(
        &self,
        target: crate::mcp_state::McpTestTarget,
    ) -> Result<crate::mcp_state::McpTestReport, String> {
        if let Ok(mut calls) = self.mcp_test_calls.lock() {
            calls.push(target.clone());
        }
        let rows = self.mcp_list().await?;
        let notice = match &target {
            crate::mcp_state::McpTestTarget::All => crate::mcp_state::summarize_mcp_rows(&rows)
                .replacen("MCP status", "MCP test finished", 1),
            crate::mcp_state::McpTestTarget::Id(id) => rows
                .iter()
                .find(|r| &r.id == id)
                .map(|r| format!("MCP test {}: {}", r.name, r.status_line))
                .unwrap_or_else(|| "MCP test: server not found".to_string()),
            crate::mcp_state::McpTestTarget::Name(name) => rows
                .iter()
                .find(|r| &r.name == name)
                .map(|r| format!("MCP test {name}: {}", r.status_line))
                .unwrap_or_else(|| format!("MCP test {name}: server not found")),
        };
        Ok(crate::mcp_state::McpTestReport { rows, notice })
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
    async fn cloud_list(&self) -> Result<Vec<crate::cloud_state::CloudProviderRowData>, String> {
        self.cloud.list().await
    }
    async fn cloud_save(
        &self,
        f: crate::cloud_state::CloudProviderFormDraft,
    ) -> Result<Vec<crate::cloud_state::CloudProviderRowData>, String> {
        self.cloud.save(f).await
    }
    async fn cloud_delete(
        &self,
        id: String,
    ) -> Result<Vec<crate::cloud_state::CloudProviderRowData>, String> {
        self.cloud.delete(id).await
    }
    async fn cloud_test_connection(
        &self,
        f: crate::cloud_state::CloudProviderFormDraft,
    ) -> Result<crate::cloud_state::CloudTestResultData, String> {
        self.cloud.test_connection(f).await
    }
    async fn cloud_fetch_models(
        &self,
        id: String,
    ) -> Result<crate::cloud_state::CloudFetchResultData, String> {
        self.cloud.fetch_models(id).await
    }
    async fn cloud_connect(&self, id: String, m: String) -> Result<String, String> {
        self.cloud.connect(id, m).await
    }
}

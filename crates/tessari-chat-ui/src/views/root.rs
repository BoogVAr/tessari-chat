//! Root window view: typed state transitions + bounded workers, no awaits on the UI path.

use std::sync::Arc;

use gpui::{
    div, px, App, AppContext, Context, Entity, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{
    Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState,
};
use gpui_component::{h_flex, v_flex};
use tessari_chat_core::chats::{Chat, ChatProject};
use tessari_chat_types::{ChatId, ProjectId};

use crate::app::{AppState, ComposerMenu, DeleteSubject, Message, RenameSubject};
use crate::send_queue::{QueueActionKind, QueueEffect, QueuedItem, SendQueue};

use super::engines::engines_panel;
use super::models::{active_model_panel, library_panel, Accelerators, LoadPreset, ModelListItem};
use super::monitor::monitor_panel;
use super::sidebar::sidebar;
use super::stats::{format_count, format_elapsed, now_millis, top_bar_stats};
use crate::theme::Theme;

/// Storage port the composition root injects (keeps the UI free of storage deps).
#[async_trait::async_trait]
pub trait ChatStore: Send + Sync {
    /// Loads conversations, most recent first.
    async fn load_chats(&self) -> std::result::Result<Vec<Chat>, String>;
    /// Persists a new conversation (optionally inside a project) and returns it.
    async fn create_chat(&self, project_id: Option<ProjectId>)
        -> std::result::Result<Chat, String>;
    /// Renames a conversation and returns the updated row.
    async fn rename_chat(
        &self,
        chat_id: ChatId,
        title: String,
    ) -> std::result::Result<Chat, String>;
    /// Loads projects, most recently updated first.
    async fn load_projects(&self) -> std::result::Result<Vec<ChatProject>, String>;
    /// Persists a new project and returns it.
    async fn create_project(&self, name: String) -> std::result::Result<ChatProject, String>;
    /// Renames a project and returns the updated row.
    async fn rename_project(
        &self,
        project_id: ProjectId,
        name: String,
    ) -> std::result::Result<ChatProject, String>;
    /// Deletes a project (its chats become ungrouped).
    async fn delete_project(&self, project_id: ProjectId) -> std::result::Result<(), String>;

    /// Searches the online model catalog (Hugging Face).
    async fn search_catalog(
        &self,
        query: &str,
    ) -> std::result::Result<Vec<crate::app::ModelSearchItem>, String>;

    /// Searches HF models optionally restricted to one `author` account.
    async fn search_catalog_author(
        &self,
        author: Option<String>,
        query: &str,
    ) -> std::result::Result<Vec<crate::app::ModelSearchItem>, String> {
        let _ = author;
        self.search_catalog(query).await
    }

    /// Fetches the official Strata catalog with full download byte sizes.
    async fn list_strata_catalog(
        &self,
    ) -> std::result::Result<Vec<crate::model_tabs::StrataCatalogRow>, String> {
        Err("Strata catalog is unavailable in this store".to_string())
    }

    /// Downloads a full Strata model set into `<models>/strata/<catalog_id>` via `strata install`.
    fn download_strata_model(
        &self,
        family: String,
        model: String,
        catalog_id: String,
        expected_total: u64,
    ) -> futures::stream::BoxStream<'static, std::result::Result<DownloadEvent, String>> {
        let _ = (family, model, catalog_id, expected_total);
        use futures::StreamExt;
        futures::stream::once(async {
            Err("Strata downloads are unavailable in this store".to_string())
        })
        .boxed()
    }

    /// Downloads one HF file into `<models>/tessari.ai/<repo_name>` for the Tessari.AI tab.
    fn download_tessari_ai_model(
        &self,
        repo_id: &str,
        file: String,
    ) -> futures::stream::BoxStream<'static, std::result::Result<DownloadEvent, String>> {
        self.download_model(repo_id, file)
    }

    /// Lists the GGUF files (quant variants) of a catalog repo.
    async fn catalog_files(
        &self,
        repo_id: &str,
    ) -> std::result::Result<Vec<crate::app::CatalogFileInfo>, String>;

    /// Downloads one catalog file into the app's models directory.
    fn download_model(
        &self,
        repo_id: &str,
        file: String,
    ) -> futures::stream::BoxStream<'static, std::result::Result<DownloadEvent, String>>;

    /// Cancels the in-flight reply: the store drops the engine request and
    /// persists whatever text already arrived.
    fn cancel_reply(&self);

    /// Answers a pending tool approval (optionally remembered for this chat only).
    async fn resolve_tool_approval(&self, allowed: bool, remember_for_chat: bool);
    /// Submits the user's answer batch for a pending `ask_user_question` call.
    async fn resolve_user_question(&self, answers: Vec<crate::user_questions::UserQuestionAnswer>) {
        let _ = answers;
    }

    /// Lists the skills registry.
    async fn load_skills(&self) -> std::result::Result<Vec<crate::app::SkillItem>, String>;
    /// Re-scans the system and installed skill folders and returns the registry.
    async fn refresh_skills(&self) -> std::result::Result<Vec<crate::app::SkillItem>, String>;
    /// Imports a .zip / .skill / SKILL.md file into the installed folder.
    async fn import_skill(
        &self,
        file: String,
    ) -> std::result::Result<Vec<crate::app::SkillItem>, String>;
    /// Registers a custom skill folder (SKILL.md inside).
    async fn register_custom_skill(
        &self,
        folder: String,
    ) -> std::result::Result<Vec<crate::app::SkillItem>, String>;

    /// Lists the installed-engines registry.
    async fn load_engines(&self) -> std::result::Result<Vec<crate::app::EngineItem>, String>;
    /// Current local model server snapshot (status, settings, telemetry ring, snippets).
    async fn server_snapshot(
        &self,
    ) -> std::result::Result<crate::server_state::ServerSnapshot, String> {
        Ok(crate::server_state::ServerSnapshot::default())
    }
    /// Starts (or keeps running) the local model server with the given settings.
    async fn server_start(
        &self,
        _settings: crate::server_state::ServerSettingsData,
    ) -> std::result::Result<crate::server_state::ServerStatusData, String> {
        Err("local model server is unavailable in this store".to_string())
    }
    /// Stops the local model server.
    async fn server_stop(
        &self,
    ) -> std::result::Result<crate::server_state::ServerStatusData, String> {
        Err("local model server is unavailable in this store".to_string())
    }
    /// Persists server settings (and applies them when running).
    async fn server_save_settings(
        &self,
        _settings: crate::server_state::ServerSettingsData,
    ) -> std::result::Result<(), String> {
        Err("server settings persistence is unavailable in this store".to_string())
    }
    /// Clears the server Activity request ring and counters.
    async fn server_clear_activity(&self) -> std::result::Result<(), String> {
        Ok(())
    }

    /// Catalog of integrations with live binary-detection and connected state.
    async fn server_integrations(
        &self,
    ) -> std::result::Result<Vec<crate::server_integrations_state::IntegrationToolDto>, String>
    {
        Ok(Vec::new())
    }

    /// Connects a one-click integration (Claude Code or Codex CLI) after starting listener.
    async fn server_connect_tool(
        &self,
        _tool_id: String,
        _allow_foreign_override: bool,
    ) -> std::result::Result<crate::server_integrations_state::ToolConnectOutcome, String> {
        Err("tool connectors are unavailable in this store".to_string())
    }

    /// Disconnects a one-click integration, restoring sidecar-backed values.
    async fn server_disconnect_tool(&self, _tool_id: String) -> std::result::Result<(), String> {
        Err("tool connectors are unavailable in this store".to_string())
    }

    /// Loads the app settings row (defaults when absent).
    async fn load_app_settings(&self) -> crate::app_settings::AppSettings;
    /// Persists the app settings row.
    async fn save_app_settings(
        &self,
        settings: &crate::app_settings::AppSettings,
    ) -> std::result::Result<(), String>;
    /// The newest installable llama.cpp builds (tag, size in MB), newest
    /// first — the visible tags the user installs pinned versions from.
    async fn list_engine_releases(&self) -> std::result::Result<Vec<(String, u64)>, String>;
    /// Installs (or updates to) the given build tag (empty = newest) and
    /// returns the refreshed registry.
    async fn install_engine(
        &self,
        tag: String,
    ) -> std::result::Result<Vec<crate::app::EngineItem>, String>;
    /// Removes an engine (files + registry row) and returns the registry.
    async fn remove_engine(
        &self,
        id: String,
    ) -> std::result::Result<Vec<crate::app::EngineItem>, String>;
    /// Installs or updates a manifest-driven provider (`turboquant`,
    /// `prism`, `atomic-engine`) and returns the refreshed registry.
    async fn install_provider_engine(
        &self,
        id: String,
    ) -> std::result::Result<Vec<crate::app::EngineItem>, String>;
    /// The newest installable version of a manifest provider.
    async fn provider_latest_tag(&self, id: String) -> std::result::Result<String, String>;
    /// Installs the MLX runtime (pip, user site) and returns the registry.
    async fn install_mlx(&self) -> std::result::Result<Vec<crate::app::EngineItem>, String>;
    /// Ollama presence: (CLI installed, server answering, served models).
    async fn ollama_status(&self) -> std::result::Result<(bool, bool, Vec<String>), String>;
    /// Strata presence: (CLI installed, binary path, version, model count).
    async fn strata_status(&self) -> std::result::Result<(bool, String, String, usize), String>;
    /// Starts `ollama serve` when installed but stopped.
    async fn start_ollama(&self) -> std::result::Result<(bool, Vec<String>), String>;
    /// Connects the active engine to the local Ollama (first model).
    async fn connect_ollama(&self) -> std::result::Result<String, String>;
    /// The recent app events for the Monitor log (oldest first).
    async fn event_log(&self) -> std::result::Result<Vec<String>, String>;
    /// Registers a remote OpenAI-compatible endpoint (Ollama, LM Studio):
    /// `url` is the base URL, `model` the served model name.
    async fn save_remote_engine(
        &self,
        id: String,
        url: String,
        model: String,
    ) -> std::result::Result<Vec<crate::app::EngineItem>, String>;
    /// Points the active engine slot at a registered remote endpoint and
    /// returns its model label.
    async fn connect_remote_engine(&self, id: String) -> std::result::Result<String, String>;

    /// Loads the saved load settings of a model, when present.
    async fn load_model_settings(
        &self,
        path: String,
    ) -> std::result::Result<Option<crate::app::ModelLoadSettings>, String>;
    /// Persists the load settings of a model for the next pick.
    async fn save_model_settings(
        &self,
        path: String,
        settings: crate::app::ModelLoadSettings,
    ) -> std::result::Result<(), String>;
    /// Persists a user message (optionally with an attachment) in the conversation.
    async fn append_user_message(
        &self,
        chat_id: ChatId,
        content: String,
        attachments: Vec<String>,
    ) -> std::result::Result<Chat, String>;
    /// Sets the chat's working directory (file/tools work happens there).
    async fn set_chat_working_dir(
        &self,
        chat_id: ChatId,
        working_dir: String,
    ) -> std::result::Result<Chat, String>;
    /// Sets the chat's execution strategy and recorded worktree directory (default: unavailable).
    async fn set_chat_worktree_binding(
        &self,
        chat_id: ChatId,
        strategy: tessari_chat_core::chats::ExecutionStrategy,
        worktree_dir: Option<String>,
    ) -> std::result::Result<Chat, String> {
        let _ = (chat_id, strategy, worktree_dir);
        Err("chat worktree strategy is unavailable in this store".to_string())
    }
    /// Whether the chat working directory is inside a Git work tree (default: false).
    async fn inspect_chat_git_worktree(
        &self,
        chat_id: ChatId,
    ) -> std::result::Result<bool, String> {
        let _ = chat_id;
        Ok(false)
    }
    /// Ensures an isolated worktree for the chat and persists `Worktree` (default: unavailable).
    async fn ensure_chat_worktree(&self, chat_id: ChatId) -> std::result::Result<Chat, String> {
        let _ = chat_id;
        Err("chat worktree creation is unavailable in this store".to_string())
    }
    /// Sets or clears (`None` = Local) the chat's remote SSH working location (default: unavailable).
    async fn set_chat_remote_target(
        &self,
        chat_id: ChatId,
        target: Option<tessari_chat_types::RemoteTarget>,
    ) -> std::result::Result<Chat, String> {
        let _ = (chat_id, target);
        Err("remote SSH working location is unavailable in this store".to_string())
    }
    /// Lists SSH hosts in the local registry (default: unavailable).
    async fn list_ssh_hosts(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_types::SshHost>, String> {
        Err("SSH host registry is unavailable in this store".to_string())
    }
    /// Reads `~/.ssh/config` read-only into concrete candidates (default: empty).
    async fn preview_ssh_config_hosts(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_types::SshConfigCandidate>, String> {
        Ok(Vec::new())
    }
    /// Adds a manually entered host draft (default: unavailable).
    async fn add_ssh_host_manual(
        &self,
        draft: tessari_chat_types::SshHostDraft,
    ) -> std::result::Result<tessari_chat_types::SshHost, String> {
        let _ = draft;
        Err("SSH host registry is unavailable in this store".to_string())
    }
    /// Imports one config candidate into the registry (default: unavailable).
    async fn import_ssh_config_candidate(
        &self,
        candidate: tessari_chat_types::SshConfigCandidate,
    ) -> std::result::Result<tessari_chat_types::SshHost, String> {
        let _ = candidate;
        Err("SSH host registry is unavailable in this store".to_string())
    }
    /// Deletes one SSH host registry row (default: unavailable).
    async fn delete_ssh_host(&self, id: String) -> std::result::Result<(), String> {
        let _ = id;
        Err("SSH host registry is unavailable in this store".to_string())
    }
    /// Runs non-interactive connection probe (default: unavailable).
    async fn test_ssh_host_connection(&self, id: String) -> std::result::Result<(), String> {
        let _ = id;
        Err("SSH transport is unavailable in this store".to_string())
    }
    /// Lists remote directory entries via SSH transport (default: unavailable).
    async fn list_remote_folder_entries(
        &self,
        host_id: String,
        remote_dir: String,
    ) -> std::result::Result<Vec<String>, String> {
        let _ = (host_id, remote_dir);
        Err("SSH transport is unavailable in this store".to_string())
    }
    /// Display label of the active engine's model.
    async fn engine_label(&self) -> String;

    /// Context window of the active engine, when known (top bar capacity).
    async fn context_window(&self) -> Option<u64>;

    /// Discovers models installed on this machine.
    async fn discover_models(&self) -> std::result::Result<Vec<ModelListItem>, String>;

    /// Removes a discovered model file from disk.
    async fn delete_model(&self, path: String) -> std::result::Result<(), String>;

    /// Starts a model on the embedded runtime with a memory placement preset
    /// and explicit accelerator choices (GPU offload / threads / mlock).
    /// Returns the engine label when the server is ready.
    async fn load_model(
        &self,
        path: String,
        preset: LoadPreset,
        context_tokens: u64,
        accelerators: Accelerators,
    ) -> std::result::Result<String, String>;

    /// Stops the active engine and releases its resources.
    async fn unload_model(&self) -> std::result::Result<(), String>;

    /// Deletes a conversation and all of its messages.
    async fn delete_chat(&self, chat_id: ChatId) -> std::result::Result<(), String>;
    /// `/compact`: compacts the chat history on demand; true when it happened.
    async fn compact_chat(&self, chat_id: ChatId) -> std::result::Result<bool, String>;

    /// Streams an assistant reply: persists user + assistant messages,
    /// yielding engine events (token deltas and usage) as they arrive.
    /// `skill` (name + SKILL.md content) injects the loaded skill's
    /// instructions as an ephemeral system note for this stream.
    fn stream_reply(
        &self,
        chat_id: ChatId,
        content: String,
        attachments: Vec<String>,
        mode: crate::app::ComposerMode,
        effort: crate::app::ComposerEffort,
        skill: Option<(String, String)>,
    ) -> futures::stream::BoxStream<'static, std::result::Result<StreamEvent, String>>;
    /// Reads a registered skill's SKILL.md by name: (canonical name, text).
    /// Powers the `/{skill}` composer command.
    async fn skill_markdown(&self, name: String) -> std::result::Result<(String, String), String>;
    /// Enables or disables a skill by registry id (`source:path`) and returns the refreshed list.
    async fn set_skill_enabled(
        &self,
        _id: String,
        _enabled: bool,
    ) -> std::result::Result<Vec<crate::app::SkillItem>, String> {
        Err("skill toggle is unavailable".to_string())
    }
    /// Lists registered non-archived plugins from the plugin registry.
    async fn load_plugins(
        &self,
    ) -> std::result::Result<Vec<crate::plugin_state::PluginItem>, String> {
        Ok(Vec::new())
    }
    /// Loads plugins, marketplaces and active plugin commands in one snapshot.
    async fn load_plugin_overview(
        &self,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Ok(crate::plugin_state::PluginOverviewData::default())
    }
    /// Re-scans home plugins folder and registered plugin folders, then returns snapshot.
    async fn scan_plugins(
        &self,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin scan is unavailable".to_string())
    }
    /// Copies a plugin folder into the home plugins directory and installs it.
    async fn install_plugin_folder(
        &self,
        _path: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin install is unavailable".to_string())
    }
    /// Clones a git repository into the home plugins directory and installs it.
    async fn install_plugin_git(
        &self,
        _url: String,
        _reference: Option<String>,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin git install is unavailable".to_string())
    }
    /// Links an existing plugin folder in place without copying.
    async fn register_external_plugin(
        &self,
        _path: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin link is unavailable".to_string())
    }
    /// Enables or disables a plugin master switch.
    async fn set_plugin_enabled(
        &self,
        _id: String,
        _enabled: bool,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin toggle is unavailable".to_string())
    }
    /// Removes (archives) a plugin registration without deleting files on disk.
    async fn remove_plugin(
        &self,
        _id: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin remove is unavailable".to_string())
    }
    /// Runs `git pull` for a git-managed plugin and applies update review rules.
    async fn update_plugin_git(
        &self,
        _id: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin update is unavailable".to_string())
    }
    /// Adds a marketplace from local path or git URL.
    async fn add_marketplace(
        &self,
        _source: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("marketplace add is unavailable".to_string())
    }
    /// Updates (pull or re-read) a marketplace.
    async fn update_marketplace(
        &self,
        _name: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("marketplace update is unavailable".to_string())
    }
    /// Removes a marketplace registration (keeps files on disk).
    async fn remove_marketplace(
        &self,
        _name: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("marketplace remove is unavailable".to_string())
    }
    /// Installs a plugin from a marketplace entry.
    async fn install_marketplace_entry(
        &self,
        _marketplace_name: String,
        _entry_name: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("marketplace install is unavailable".to_string())
    }
    /// Enables or disables external command hook execution trust for a plugin.
    async fn set_plugin_command_trust(
        &self,
        _id: String,
        _trust: bool,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin trust toggle is unavailable".to_string())
    }
    /// Accepts updated plugin capabilities after review (clears review pause).
    async fn apply_plugin_capability_update(
        &self,
        _id: String,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin capability review is unavailable".to_string())
    }
    /// Renders active plugin slash command body expanded with arguments.
    async fn render_plugin_command(
        &self,
        _name: String,
        _args: String,
    ) -> std::result::Result<String, String> {
        Err("plugin command execution is unavailable".to_string())
    }
    /// Syncs active plugin skills and MCP servers and returns fresh overview.
    async fn sync_plugins_and_skills(
        &self,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        self.load_plugin_overview().await
    }
    /// Persists per-rule declarative hook enable flag for a plugin.
    async fn set_plugin_hook_item_enabled(
        &self,
        _plugin_id: String,
        _rule_key: String,
        _enabled: bool,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin hook item toggle is unavailable".to_string())
    }
    /// Persists per-entry command hook enable flag for a plugin.
    async fn set_plugin_command_item_enabled(
        &self,
        _plugin_id: String,
        _entry_key: String,
        _enabled: bool,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin command item toggle is unavailable".to_string())
    }
    /// Persists per-server MCP enable flag for a plugin and reconciles live servers.
    async fn set_plugin_mcp_item_enabled(
        &self,
        _plugin_id: String,
        _server_key: String,
        _enabled: bool,
    ) -> std::result::Result<crate::plugin_state::PluginOverviewData, String> {
        Err("plugin mcp item toggle is unavailable".to_string())
    }
    /// Lists masked MCP server configs and current health text.
    async fn mcp_list(
        &self,
    ) -> std::result::Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        Ok(Vec::new())
    }
    /// Connects all DB-enabled MCP servers (no-op default for in-memory fakes).
    async fn connect_enabled_mcp(&self) -> std::result::Result<(), String> {
        Ok(())
    }
    /// Creates or updates an MCP server from a form draft; enabled servers connect right away.
    async fn mcp_save(
        &self,
        _form: crate::mcp_state::McpFormDraft,
    ) -> std::result::Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        Err("MCP management is unavailable in this store".to_string())
    }
    /// Deletes one MCP server and closes its live session (caller enforces confirmation).
    async fn mcp_delete(
        &self,
        _server_id: String,
    ) -> std::result::Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        Err("MCP management is unavailable in this store".to_string())
    }
    /// Atomically imports pasted MCP JSON (mcpServers or supported dialects).
    async fn mcp_import_json(
        &self,
        _text: String,
    ) -> std::result::Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        Err("MCP import is unavailable in this store".to_string())
    }
    /// Persists enabled flag and connects/disables the live session.
    async fn mcp_set_enabled(
        &self,
        _server_id: String,
        _enabled: bool,
    ) -> std::result::Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        Err("MCP management is unavailable in this store".to_string())
    }
    /// Returns cached tool names for one MCP server (never spawns a process).
    async fn mcp_cached_tool_names(
        &self,
        _server_id: String,
    ) -> std::result::Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Returns map of server_id -> disabled original tool names.
    async fn mcp_disabled_tools_map(
        &self,
    ) -> std::result::Result<
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
        String,
    > {
        Ok(std::collections::BTreeMap::new())
    }
    /// Persists per-tool enabled state and returns updated disabled map.
    async fn mcp_set_tool_enabled(
        &self,
        _server_id: String,
        _tool_name: String,
        _enabled: bool,
    ) -> std::result::Result<
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
        String,
    > {
        Err("MCP per-tool settings unavailable".to_string())
    }
    /// Validates and persists the models download folder override (`""` resets to default).
    async fn models_dir_apply(&self, candidate: String) -> std::result::Result<String, String> {
        let normalized = tessari_chat_constants::models_dir::validate_models_dir_input(&candidate)?;
        let mut settings = self.load_app_settings().await;
        settings.models_dir = normalized.clone();
        self.save_app_settings(&settings).await?;
        Ok(normalized)
    }
    /// Runs MCP healthchecks (`All`, one `Id`, or one `Name` even when disabled).
    async fn mcp_test(
        &self,
        _target: crate::mcp_state::McpTestTarget,
    ) -> std::result::Result<crate::mcp_state::McpTestReport, String> {
        Err("MCP healthcheck is unavailable in this store".to_string())
    }
    /// Runs OAuth 2.1 sign-in for one server (browser opened only by user click path).
    async fn mcp_sign_in_oauth(
        &self,
        _server_id: String,
    ) -> std::result::Result<Vec<crate::mcp_state::McpServerRowData>, String> {
        Err("MCP OAuth sign-in is unavailable in this store".to_string())
    }
    /// Persists a loaded skill as a system message (the `/{skill}` command
    /// without args) and returns the updated chat.
    async fn inject_skill(
        &self,
        chat_id: ChatId,
        name: String,
        content: String,
    ) -> std::result::Result<Chat, String>;

    /// Lists saved cloud provider configs as masked rows (never raw keys).
    async fn cloud_list(
        &self,
    ) -> std::result::Result<Vec<crate::cloud_state::CloudProviderRowData>, String> {
        Ok(Vec::new())
    }
    /// Creates or updates one cloud provider config in DB without network calls.
    async fn cloud_save(
        &self,
        _form: crate::cloud_state::CloudProviderFormDraft,
    ) -> std::result::Result<Vec<crate::cloud_state::CloudProviderRowData>, String> {
        Err("cloud provider storage is unavailable in this store".to_string())
    }
    /// Deletes one cloud provider config by id and returns refreshed masked rows.
    async fn cloud_delete(
        &self,
        _id: String,
    ) -> std::result::Result<Vec<crate::cloud_state::CloudProviderRowData>, String> {
        Err("cloud provider storage is unavailable in this store".to_string())
    }
    /// Tests connection of current form draft (stored key used when key input blank or mask).
    async fn cloud_test_connection(
        &self,
        _form: crate::cloud_state::CloudProviderFormDraft,
    ) -> std::result::Result<crate::cloud_state::CloudTestResultData, String> {
        Err("cloud connection testing is unavailable in this store".to_string())
    }
    /// Fetches live models for a saved config id and updates models_cache only on non-empty success.
    async fn cloud_fetch_models(
        &self,
        _id: String,
    ) -> std::result::Result<crate::cloud_state::CloudFetchResultData, String> {
        Err("cloud model fetch is unavailable in this store".to_string())
    }
    /// Activates one saved cloud model into the active engine slot used by chat and Server.
    async fn cloud_connect(
        &self,
        _id: String,
        _model_id: String,
    ) -> std::result::Result<String, String> {
        Err("cloud model activation is unavailable in this store".to_string())
    }
}

/// Events of a streaming reply.
#[derive(Debug, Clone)]
pub enum StreamEvent {
    /// A chunk of assistant text.
    Token(String),
    /// A chunk of the model's reasoning (thinking) text.
    Reasoning(String),
    /// Final usage statistics.
    Usage {
        /// Prompt tokens.
        prompt_tokens: u64,
        /// Completion tokens.
        completion_tokens: u64,
        /// Reasoning tokens inside the completion count (0 when the engine
        /// does not break the completion down).
        reasoning_tokens: u64,
    },
    /// The model asked for a tool (it runs next, inside the working dir).
    ToolCall {
        /// Tool name.
        name: String,
        /// What the call targets (file path, command) for the live row.
        target: String,
        /// Full JSON arguments for target label and draft metrics.
        arguments: String,
    },
    /// A tool call finished executing with real outcome.
    ToolFinished {
        /// Tool name.
        name: String,
        /// Bounded output preview for live row expansion.
        output: String,
        /// Whether execution failed.
        failed: bool,
    },
    /// Live bounded draft of a tool call still streaming its arguments.
    ToolDraft {
        /// Stream index (stable identity of this call in the round).
        index: u64,
        /// Tool name so far.
        name: String,
        /// Target file path so far.
        target: String,
        /// UTF-8 bytes of body argument written so far.
        bytes: u64,
        /// Line count of body argument so far.
        lines: u64,
        /// Up to 3 trailing body lines.
        tail: String,
    },
    /// A write tool needs the user's decision (approvals dock).
    ToolApproval {
        /// Approval request id.
        id: String,
        /// Tool name.
        name: String,
        /// Arguments as a JSON object string.
        arguments: String,
    },
    /// Assistant asked the user a batch of questions (`ask_user_question`).
    UserQuestion(crate::user_questions::UserQuestionPrompt),
    /// The model's chat template rejected a reasoning effort and named the
    /// levels it supports; the UI offers exactly these from now on.
    SupportedEfforts(Vec<String>),
    /// The context window is filling up (W-X5 policy from Settings): the
    /// last prompt used `used_pct` percent; `action` says what to do.
    ContextFill {
        /// Percent of the window the last prompt used.
        used_pct: u8,
        /// The configured action.
        action: crate::app_settings::ContextFillAction,
    },
    /// The model published the live task checklist.
    TodoList(Vec<crate::app::TaskItem>),
    /// Conversation state after persistence.
    Chat(Chat),
    /// Non-error notice emitted by a plugin hook (`notify` / hook status).
    PluginHookNotice(String),
}

fn stream_event_to_message(event: std::result::Result<StreamEvent, String>) -> (Message, bool) {
    match event {
        Ok(StreamEvent::Token(delta)) => (Message::ReplyToken { delta }, false),
        Ok(StreamEvent::Reasoning(delta)) => (Message::ReplyReasoning { delta }, false),
        Ok(StreamEvent::ToolApproval {
            id,
            name,
            arguments,
        }) => (
            Message::ToolApproval {
                id,
                name,
                arguments,
            },
            false,
        ),
        Ok(StreamEvent::TodoList(tasks)) => (Message::TodoList(tasks), false),
        Ok(StreamEvent::UserQuestion(prompt)) => (Message::UserQuestionReceived(prompt), false),
        Ok(StreamEvent::Usage {
            prompt_tokens,
            completion_tokens,
            reasoning_tokens,
        }) => (
            Message::ReplyUsage {
                prompt_tokens,
                completion_tokens,
                reasoning_tokens,
            },
            false,
        ),
        Ok(StreamEvent::Chat(chat)) => (Message::ChatUpserted(chat), false),
        Ok(StreamEvent::ToolCall {
            name,
            target,
            arguments,
        }) => (
            Message::ReplyTool {
                name,
                target,
                arguments,
            },
            false,
        ),
        Ok(StreamEvent::ToolFinished {
            name,
            output,
            failed,
        }) => (
            Message::ReplyToolFinished {
                name,
                output,
                failed,
            },
            false,
        ),
        Ok(StreamEvent::ToolDraft {
            index,
            name,
            target,
            bytes,
            lines,
            tail,
        }) => (
            Message::ReplyToolDraft {
                index,
                name,
                target,
                bytes,
                lines,
                tail,
            },
            false,
        ),
        Ok(StreamEvent::SupportedEfforts(levels)) => (Message::SupportedEfforts(levels), false),
        Ok(StreamEvent::ContextFill { used_pct, action }) => {
            (Message::ContextFill { used_pct, action }, false)
        }
        Ok(StreamEvent::PluginHookNotice(text)) => (Message::SkillStatusNotice(Some(text)), false),
        Err(error) => (Message::Error(error), true),
    }
}

/// Events of a catalog file download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    /// Total bytes expected (0 = unknown).
    Total {
        /// Total bytes.
        total: u64,
    },
    /// Downloaded bytes so far.
    Progress {
        /// Downloaded bytes.
        downloaded: u64,
    },
    /// The file landed on disk.
    Finished,
}

/// Root view: owns the ephemeral UI state and drives the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnCancelKind {
    Normal,
    UserStop,
    SendNow,
}

pub struct RootView {
    pub(crate) state: AppState,
    pub(crate) store: Arc<dyn ChatStore>,
    pub(crate) composer: Entity<TextareaState>,
    /// System-prompt editor on the Settings screen.
    pub(crate) settings_prompt_input: Entity<TextareaState>,
    pub(crate) mcp_inputs: super::settings_mcp_form::McpFormInputs,
    pub(crate) mcp_market_inputs: super::settings_mcp_market_inputs::McpMarketInputs,
    pub(crate) mcp_kv_rows: super::settings_mcp_kv::KvRowsState,
    pub(crate) mcp_tool_panel: crate::mcp_tools_panel::McpToolPanelState,
    pub(crate) cloud_ui: crate::launch_cloud_state::LaunchCloudState,
    pub(crate) cloud_inputs: super::cloud_providers_inputs::CloudInputs,
    pub(crate) models_dir_input: gpui::Entity<gpui_component::input::InputState>,
    pub(crate) models_dir_pending_input: Option<String>,
    pub(crate) models_dir_error: Option<String>,
    pub(crate) models_dir_busy: bool,
    pub(crate) plugin_items: Vec<crate::plugin_state::PluginItem>,
    pub(crate) plugin_marketplaces: Vec<crate::plugin_state::MarketplaceItem>,
    pub(crate) plugin_commands: Vec<crate::plugin_state::PluginCommandItem>,
    pub(crate) plugin_detail_id: Option<String>,
    pub(crate) plugins_tab: crate::plugin_state::PluginsTab,
    pub(crate) plugins_error: Option<String>,
    pub(crate) plugins_notice: Option<String>,
    pub(crate) plugin_folder_input: gpui::Entity<gpui_component::input::InputState>,
    pub(crate) plugin_git_url_input: gpui::Entity<gpui_component::input::InputState>,
    pub(crate) plugin_git_ref_input: gpui::Entity<gpui_component::input::InputState>,
    pub(crate) plugin_external_input: gpui::Entity<gpui_component::input::InputState>,
    pub(crate) plugin_marketplace_input: gpui::Entity<gpui_component::input::InputState>,
    /// The loaded system prompt has not reached the Textarea yet (applied at
    /// render time, where the window is available).
    settings_prompt_dirty: bool,
    /// Shared input for inline-renaming sidebar items.
    pub(crate) rename_input: Entity<InputState>,
    pub(crate) preset: LoadPreset,
    /// Selected context window size in thousands of tokens (models view).
    pub(crate) context_k: u32,
    /// GPU layer offload for the next load (W-X2).
    pub(crate) gpu_layers: tessari_chat_core::engines::GpuLayers,
    /// CPU threads for the next load; 0 = server default (W-X2).
    pub(crate) threads: u32,
    /// Pin the loaded model in RAM for the next load (W-X2).
    pub(crate) mlock: bool,
    /// Whether the effort-menu TOKEN LIMIT section is expanded.
    pub(crate) token_limit_open: bool,
    /// Draft model path for speculative decoding; None = off (W-X1).
    pub(crate) draft_model_path: Option<String>,
    /// How many tokens the drafter proposes per step (W-X1).
    pub(crate) draft_max_tokens: u8,
    /// KV-cache quantization for keys and values (W-X4).
    pub(crate) kv_cache: tessari_chat_core::engines::CacheType,
    /// Flash attention for the next load (W-X4).
    pub(crate) flash_attn: bool,
    /// Untouched model pages may stay on the SSD (memory-map); false keeps
    /// the whole model resident in RAM (W-X4 tiering).
    pub(crate) ssd_spill: bool,
    /// GPU cache in MiB for MoE experts kept in CPU RAM; 0 = off (W-X4).
    pub(crate) moe_cache_mib: u32,
    /// Keep MoE expert tensors in the CPU buffer (W-X4 tiering).
    pub(crate) experts_in_ram: bool,
    /// Strata drafter: DFlash2 block-diffusion instead of MTP.
    pub(crate) dflash2: bool,
    /// Custom context input; a valid value overrides the chips.
    pub(crate) context_custom: Entity<InputState>,
    /// Remote-engine endpoint input (Engines page).
    pub(crate) remote_url_input: Entity<InputState>,
    /// Remote-engine model input (Engines page).
    pub(crate) remote_model_input: Entity<InputState>,
    /// Model row selected on the model page (drives the Load button).
    pub(crate) selected_model_path: Option<String>,
    /// Online catalog search box.
    pub(crate) catalog_search_input: Entity<InputState>,
    pub(crate) server_port_input: Entity<InputState>,
    pub(crate) server_prefix_input: Entity<InputState>,
    pub(crate) server_key_input: Entity<InputState>,
    pub(crate) server_cors_input: Entity<InputState>,
    pub(crate) server_search_input: Entity<InputState>,
    pub(crate) server_tool_search_input: Entity<InputState>,
    pub(crate) server_refreshing: bool,
    pub(crate) server_seq_counter: u64,
    pub(crate) server_polling_started: bool,
    pub(crate) server_tools_loading: bool,
    pub(crate) server_last_synced: [String; 4],
    pub(crate) server_search_synced: String,
    pub(crate) server_tool_search_synced: String,
    /// Scroll handle of the conversation column (auto-stick to the bottom).
    pub(crate) messages_scroll: gpui::ScrollHandle,
    pub(crate) active_model_scroll: gpui::ScrollHandle,
    pub(crate) model_menu_scroll: gpui::ScrollHandle,
    pub(crate) draft_menu_scroll: gpui::ScrollHandle,
    pub(crate) context_menu_scroll: gpui::ScrollHandle,
    pub(crate) settings_scroll: gpui::ScrollHandle,
    pub(crate) mcp_tools_list_scroll: gpui::ScrollHandle,
    pub(crate) user_question_scroll: gpui::ScrollHandle,
    pub(crate) send_queue_list_scroll: gpui::ScrollHandle,
    pub(crate) error_full_text_scroll: gpui::ScrollHandle,
    pub(crate) palette_options_scroll: gpui::ScrollHandle,
    pub(crate) sidebar_marquee: crate::sidebar_marquee::MarqueeState,
    pub(crate) catalog_results_scroll: gpui::ScrollHandle,
    pub(crate) strata_variant_scroll: gpui::ScrollHandle,
    pub(crate) file_select_scroll: gpui::ScrollHandle,
    /// Whether the conversation view auto-sticks to the bottom. Scrolling
    /// up unpins it (the streaming tokens no longer yank the view), scrolling
    /// down or sending a message pins it back.
    stick_to_bottom: bool,
    /// Last rendered message count (detects new messages for auto-scroll).
    pub(crate) seen_message_count: usize,
    /// Highlighted row of the `/` command palette (arrow-key selection).
    palette_index: usize,
    /// Whether the slash command palette popup is open (owns popup search focus).
    palette_open: bool,
    /// Search input inside the command palette popup (first row of the popup).
    palette_search: Entity<InputState>,
    /// Pending initial search text to push into the popup search input in `render`.
    palette_seed: Option<String>,
    /// Per-question custom answer inputs for the open question card.
    pub(crate) user_question_inputs: Vec<Entity<InputState>>,
    /// Prompt id the custom inputs were created for (recreate on new prompt).
    user_question_inputs_for: Option<String>,
    /// Skill instructions to inject into the NEXT stream only (the
    /// `/{skill} args` composer command sets it before re-sending).
    pending_skill: Option<(String, String)>,
    /// In-memory per-`ChatId` send queue (session lifetime).
    pub(crate) send_queue: SendQueue,
    pub(crate) worktree_strategy: crate::worktree_strategy::StrategyUiState,
    pub(crate) worktree_git: std::collections::HashMap<ChatId, bool>,
    pub(crate) ssh_ui: crate::ssh_state::SshUiState,
    pub(crate) ssh_inputs: super::settings_ssh::SshInputs,
    /// Chat of the currently streaming turn when known (`None` while idle).
    pub(crate) active_turn_chat: Option<ChatId>,
    /// Why the active turn is being cancelled (explicit Stop vs `Send now`).
    turn_cancel_kind: TurnCancelKind,
    /// Monotonic turn generation so a stale pump never clobbers a newer one.
    reply_gen: u64,
    /// In-flight download forwarding tasks, keyed by `repo/file`; dropping a
    /// task cancels the download (the store stream aborts on drop).
    download_tasks: std::collections::HashMap<String, gpui::Task<()>>,
}

impl RootView {
    /// Creates the view, wires the composer input and starts the initial load.
    pub fn new(store: Arc<dyn ChatStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx
            .new(|cx| TextareaState::new(window, cx).placeholder(composer_placeholder_text(false)));
        let settings_prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("System prompt applied to every chat…")
        });
        let palette_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search commands and skills..."));
        cx.subscribe(&composer, |this, _, event: &InputEvent, cx| {
            let text = this.composer.read(cx).value().to_string();
            if matches!(event, InputEvent::Focus)
                && this.palette_open
                && this.palette_seed.is_none()
            {
                this.close_palette_popup();
            }
            this.dispatch(Message::DraftChanged(text), cx);
        })
        .detach();
        cx.subscribe(&palette_search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.palette_index = 0;
                cx.notify();
            }
        })
        .detach();
        // The system-prompt editor feeds the settings row live.
        cx.subscribe(
            &settings_prompt_input,
            |this, _, _event: &InputEvent, cx| {
                let text = this.settings_prompt_input.read(cx).value().to_string();
                if text != this.state.app_settings.system_prompt {
                    let mut settings = this.state.app_settings.clone();
                    settings.system_prompt = text;
                    this.dispatch(Message::AppSettingsChanged(settings), cx);
                }
            },
        )
        .detach();
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Name…"));
        let context_custom = cx.new(|cx| InputState::new(window, cx).placeholder("Custom"));
        let remote_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:11434/v1"));
        let remote_model_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Model name (e.g. qwen2.5)"));
        let catalog_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search models on Hugging Face…"));
        let server_port_input = cx.new(|cx| InputState::new(window, cx).placeholder("48731"));
        let server_prefix_input = cx.new(|cx| InputState::new(window, cx).placeholder("/v1"));
        let server_key_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("API key (optional on loopback)"));
        let server_cors_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional browser origin (e.g. http://localhost:3000)")
        });
        let server_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Client, model or request ID..."));
        cx.subscribe(&server_port_input, |this, _i, _e: &InputEvent, cx| {
            let v = this.server_port_input.read(cx).value().to_string();
            this.server_last_synced[0] = v.clone();
            this.dispatch(
                Message::ServerDraftChanged(crate::server_state::ServerDraftField::Port, v),
                cx,
            );
        })
        .detach();
        cx.subscribe(&server_prefix_input, |this, _i, _e: &InputEvent, cx| {
            let v = this.server_prefix_input.read(cx).value().to_string();
            this.server_last_synced[1] = v.clone();
            this.dispatch(
                Message::ServerDraftChanged(crate::server_state::ServerDraftField::Prefix, v),
                cx,
            );
        })
        .detach();
        cx.subscribe(&server_key_input, |this, _i, _e: &InputEvent, cx| {
            let v = this.server_key_input.read(cx).value().to_string();
            this.server_last_synced[2] = v.clone();
            this.dispatch(
                Message::ServerDraftChanged(crate::server_state::ServerDraftField::ApiKey, v),
                cx,
            );
        })
        .detach();
        cx.subscribe(&server_cors_input, |this, _i, _e: &InputEvent, cx| {
            let v = this.server_cors_input.read(cx).value().to_string();
            this.server_last_synced[3] = v.clone();
            this.dispatch(
                Message::ServerDraftChanged(crate::server_state::ServerDraftField::Cors, v),
                cx,
            );
        })
        .detach();
        cx.subscribe(&server_search_input, |this, _i, _e: &InputEvent, cx| {
            let v = this.server_search_input.read(cx).value().to_string();
            this.server_search_synced = v.clone();
            this.dispatch(Message::ServerSearchChanged(v), cx);
        })
        .detach();
        let server_tool_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find a tool..."));
        cx.subscribe(
            &server_tool_search_input,
            |this, _i, _e: &InputEvent, cx| {
                let v = this.server_tool_search_input.read(cx).value().to_string();
                this.server_tool_search_synced = v.clone();
                this.dispatch(Message::ServerToolSearchChanged(v), cx);
            },
        )
        .detach();
        cx.subscribe(&context_custom, |this, _input, _event: &InputEvent, cx| {
            if this.state.context_custom_mode {
                RootView::persist_launch_settings(this, cx);
            }
        })
        .detach();
        cx.subscribe(
            &catalog_search_input,
            |_this, _input, _event: &InputEvent, cx| {
                cx.notify();
            },
        )
        .detach();
        let mut view = Self {
            state: AppState::default(),
            store: store.clone(),
            composer,
            settings_prompt_input,
            mcp_inputs: super::settings_mcp_form::McpFormInputs::new(window, cx),
            mcp_market_inputs: super::settings_mcp_market_inputs::McpMarketInputs::new(window, cx),
            mcp_kv_rows: super::settings_mcp_kv::KvRowsState::new(),
            mcp_tool_panel: crate::mcp_tools_panel::McpToolPanelState::default(),
            cloud_ui: crate::launch_cloud_state::LaunchCloudState::default(),
            cloud_inputs: super::cloud_providers_inputs::CloudInputs::new(window, cx),
            models_dir_input: cx.new(|cx| {
                gpui_component::input::InputState::new(window, cx)
                    .placeholder("Default models folder")
            }),
            models_dir_pending_input: None,
            models_dir_error: None,
            models_dir_busy: false,
            plugin_items: Vec::new(),
            plugin_marketplaces: Vec::new(),
            plugin_commands: Vec::new(),
            plugin_detail_id: None,
            plugins_tab: crate::plugin_state::PluginsTab::default(),
            plugins_error: None,
            plugins_notice: None,
            plugin_folder_input: cx.new(|cx| {
                gpui_component::input::InputState::new(window, cx)
                    .placeholder("Absolute path to plugin folder to copy")
            }),
            plugin_git_url_input: cx.new(|cx| {
                gpui_component::input::InputState::new(window, cx)
                    .placeholder("https://github.com/owner/plugin.git or file://...")
            }),
            plugin_git_ref_input: cx.new(|cx| {
                gpui_component::input::InputState::new(window, cx)
                    .placeholder("Optional branch or tag (empty = default)")
            }),
            plugin_external_input: cx.new(|cx| {
                gpui_component::input::InputState::new(window, cx)
                    .placeholder("Existing plugin folder path (linked in place)")
            }),
            plugin_marketplace_input: cx.new(|cx| {
                gpui_component::input::InputState::new(window, cx)
                    .placeholder("Marketplace folder, marketplace.json or git URL")
            }),
            settings_prompt_dirty: false,
            rename_input,
            preset: LoadPreset::Balanced,
            context_k: 16,
            gpu_layers: tessari_chat_core::engines::GpuLayers::All,
            threads: 0,
            mlock: false,
            token_limit_open: false,
            draft_model_path: None,
            draft_max_tokens: 3,
            kv_cache: tessari_chat_core::engines::CacheType::F16,
            flash_attn: false,
            ssd_spill: true,
            moe_cache_mib: 0,
            experts_in_ram: false,
            dflash2: false,
            context_custom,
            remote_url_input,
            remote_model_input,
            selected_model_path: None,
            catalog_search_input,
            server_port_input,
            server_prefix_input,
            server_key_input,
            server_cors_input,
            server_search_input,
            server_tool_search_input,
            server_refreshing: false,
            server_seq_counter: 0,
            server_polling_started: false,
            server_tools_loading: false,
            server_last_synced: vec![
                "48731".to_string(),
                "/v1".to_string(),
                String::new(),
                String::new(),
            ]
            .try_into()
            .unwrap_or_else(|_| [String::new(), String::new(), String::new(), String::new()]),
            server_search_synced: String::new(),
            server_tool_search_synced: String::new(),
            messages_scroll: gpui::ScrollHandle::default(),
            active_model_scroll: gpui::ScrollHandle::default(),
            model_menu_scroll: gpui::ScrollHandle::default(),
            draft_menu_scroll: gpui::ScrollHandle::default(),
            context_menu_scroll: gpui::ScrollHandle::default(),
            settings_scroll: gpui::ScrollHandle::default(),
            mcp_tools_list_scroll: gpui::ScrollHandle::default(),
            user_question_scroll: gpui::ScrollHandle::default(),
            send_queue_list_scroll: gpui::ScrollHandle::default(),
            error_full_text_scroll: gpui::ScrollHandle::default(),
            palette_options_scroll: gpui::ScrollHandle::default(),
            sidebar_marquee: crate::sidebar_marquee::MarqueeState::default(),
            catalog_results_scroll: gpui::ScrollHandle::default(),
            strata_variant_scroll: gpui::ScrollHandle::default(),
            file_select_scroll: gpui::ScrollHandle::default(),
            stick_to_bottom: true,
            seen_message_count: 0,
            palette_index: 0,
            palette_open: false,
            palette_search,
            palette_seed: None,
            user_question_inputs: Vec::new(),
            user_question_inputs_for: None,
            pending_skill: None,
            send_queue: SendQueue::new(),
            worktree_strategy: crate::worktree_strategy::StrategyUiState::default(),
            worktree_git: std::collections::HashMap::new(),
            ssh_ui: crate::ssh_state::SshUiState::default(),
            ssh_inputs: super::settings_ssh::SshInputs::new(window, cx),
            active_turn_chat: None,
            turn_cancel_kind: TurnCancelKind::Normal,
            reply_gen: 0,
            download_tasks: std::collections::HashMap::new(),
        };
        view.reload_chats(cx);
        view.reload_models(cx);
        view.reload_projects(cx);
        view.refresh_skills(cx);
        view.sync_plugins_startup(cx);
        view.refresh_engines(cx);
        view.refresh_mcp(cx);
        let store = view.store.clone();
        cx.spawn(async move |this, cx| {
            let label = store.engine_label().await;
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::EngineLabel(label), cx)
            });
            let window = store.context_window().await;
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::ContextWindow(window), cx)
            });
        })
        .detach();
        let connect_store = view.store.clone();
        cx.spawn(async move |this, cx| {
            let _ = connect_store.connect_enabled_mcp().await;
            if let Ok(rows) = connect_store.mcp_list().await {
                let _ = this.update(&mut *cx, |v, cx| {
                    v.dispatch(
                        Message::McpPage(crate::mcp_state::McpPageMsg::Loaded(rows)),
                        cx,
                    );
                });
            }
        })
        .detach();
        view
    }

    fn theme(&self) -> Theme {
        Theme::dark()
    }

    pub(crate) fn dispatch(&mut self, message: Message, cx: &mut Context<Self>) {
        match &message {
            // A fresh slash-word typed in the chat composer opens the palette,
            // which moves focus and search text into its own search input.
            Message::DraftChanged(text) => {
                if !self.palette_open && crate::commands::palette_open_for_draft(text, false) {
                    let query = crate::commands::palette_query_from_draft(text);
                    self.palette_open = true;
                    self.palette_index = 0;
                    self.palette_seed = Some(query);
                }
            }
            // Opening the Engines or Monitor page refreshes the probe that
            // backs its Ollama row / log view.
            Message::Nav(crate::app::NavSection::Engines) => {
                self.refresh_ollama_status(cx);
                self.refresh_strata_status(cx);
            }
            Message::Nav(crate::app::NavSection::Monitor) => self.refresh_event_log(cx),
            Message::Nav(crate::app::NavSection::CloudProviders) => {
                self.cloud_refresh_rows(cx);
            }
            Message::Nav(crate::app::NavSection::Settings)
                if self.state.settings_screen == crate::app::SettingsScreen::Mcp =>
            {
                self.refresh_mcp(cx);
            }
            Message::SetSettingsScreen(screen) if *screen == crate::app::SettingsScreen::Mcp => {
                self.refresh_mcp(cx);
            }
            Message::SetSettingsScreen(screen)
                if *screen == crate::app::SettingsScreen::Plugins =>
            {
                self.refresh_plugins(cx);
            }
            // Models arrived: restore the last selected model (and through
            // it the saved launch settings) so a restart doesn't reset the
            // context size and accelerators to defaults.
            Message::ModelsLoaded(models) => {
                if self.selected_model_path.is_none() {
                    let last = self.state.app_settings.last_model_path.clone();
                    if !last.is_empty() && models.iter().any(|model| model.path == last) {
                        self.selected_model_path = Some(last.clone());
                        self.apply_model_settings(last, cx);
                    }
                }
            }
            // The settings row moved: apply it, then persist it.
            Message::AppSettingsChanged(settings) => {
                self.state.app_settings = settings.clone();
                let store = self.store.clone();
                let settings = settings.clone();
                cx.spawn(async move |_this, _cx| {
                    let _ = store.save_app_settings(&settings).await;
                })
                .detach();
            }
            Message::SupportedEfforts(levels) => {
                // Persist the learned levels under this model's path so the
                // menu survives app restarts and model switches.
                let key = self
                    .state
                    .loaded_model_path
                    .clone()
                    .unwrap_or_else(|| "default".to_string());
                let mut settings = self.state.app_settings.clone();
                settings.effort_levels.insert(key, levels.clone());
                self.state.app_settings = settings.clone();
                let store = self.store.clone();
                cx.spawn(async move |_this, _cx| {
                    let _ = store.save_app_settings(&settings).await;
                })
                .detach();
            }
            Message::AppSettingsLoaded(settings) => {
                // Apply the saved composer/load defaults on launch. The
                // prompt Textarea is filled at render time (window lives there).
                self.state.effort = settings.defaults.effort;
                self.state.mode = settings.defaults.mode;
                self.preset = settings.defaults.preset;
                self.settings_prompt_dirty = true;
            }
            _ => {}
        }
        let selected_catalog_tab = match &message {
            Message::SelectCatalogTab(tab) => Some(*tab),
            _ => None,
        };
        let selected_chat = match &message {
            Message::SelectChat(id) => Some(*id),
            _ => None,
        };
        let entered_server = matches!(&message, Message::Nav(crate::app::NavSection::Server));
        let model_loaded = matches!(&message, Message::ModelLoadFinished(_));
        let strategy_sync = matches!(
            &message,
            Message::ChatsLoaded(_)
                | Message::SelectChat(_)
                | Message::ChatUpserted(_)
                | Message::NewChat
        );
        let strategy_check = matches!(&message, Message::ChatsLoaded(_) | Message::SelectChat(_));
        self.state.update(message);
        if strategy_sync {
            self.sync_worktree_strategy_from_chat();
        }
        if strategy_check {
            self.strategy_check_git_eligibility(cx);
        }
        if let Some(selected_id) = selected_chat {
            let slot_busy = self.state.streaming.is_some() || self.active_turn_chat.is_some();
            if !slot_busy {
                if let Some(QueueEffect::Start(item)) = self
                    .send_queue
                    .kick_if_idle(selected_id, false)
                    .into_iter()
                    .next()
                {
                    self.launch_queued(item, cx);
                }
            }
        }
        if entered_server {
            self.enter_server_page(cx);
        }
        if model_loaded {
            self.refresh_context_window(cx);
        }
        if let Some(tab) = selected_catalog_tab {
            match tab {
                crate::model_tabs::ModelTab::Strata => {
                    if !self.state.strata_catalog_loaded && !self.state.strata_catalog_loading {
                        self.load_strata_catalog(cx);
                    }
                }
                _ => self.run_catalog_search(cx),
            }
        }
        cx.notify();
    }

    fn resolve_approval(
        &mut self,
        id: String,
        allowed: bool,
        remember_for_chat: bool,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        cx.spawn(async move |_this, _cx| {
            store
                .resolve_tool_approval(allowed, remember_for_chat)
                .await;
        })
        .detach();
        self.dispatch(Message::ApprovalResolved { id }, cx);
    }

    fn reload_models(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.discover_models().await {
                Ok(models) => Message::ModelsLoaded(models),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Loads the installed-engines registry into the app state.
    pub(crate) fn refresh_engines(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.load_engines().await {
                Ok(engines) => Message::EnginesLoaded(engines),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Runs the engine update check and stores the newest build tag plus
    /// the visible tag list the user installs from (versions stay pinned);
    /// also fetches the manifest providers' newest versions (TurboQuant,
    /// Prism, Atomic Engine).
    pub(crate) fn check_engine_updates(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.list_engine_releases().await {
                Ok(releases) => Message::EngineLatestChecked {
                    latest: releases.first().map(|(tag, _)| tag.clone()),
                    releases,
                },
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            let mut tags = Vec::new();
            for id in ["turboquant", "prism", "atomic-engine"] {
                if let Ok(tag) = store.provider_latest_tag(id.to_string()).await {
                    tags.push((id.to_string(), tag));
                }
            }
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::ProviderTagsLoaded(tags), cx)
            });
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::EngineBusy(false), cx)
            });
        })
        .detach();
    }

    /// Installs or updates a manifest-driven provider (turboquant, prism,
    /// atomic-engine); the registry reloads on completion.
    pub(crate) fn install_provider_engine(&mut self, id: String, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.install_provider_engine(id).await {
                Ok(engines) => Message::EnginesLoaded(engines),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::EngineBusy(false), cx)
            });
        })
        .detach();
    }

    /// Installs the MLX runtime (pip user site); the registry reloads on
    /// completion.
    pub(crate) fn install_mlx_engine(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.install_mlx().await {
                Ok(engines) => Message::EnginesLoaded(engines),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::EngineBusy(false), cx)
            });
        })
        .detach();
    }

    /// Probes the Ollama CLI/server for the Engines page row.
    pub(crate) fn refresh_ollama_status(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.ollama_status().await {
                Ok(status) => Message::OllamaStatusLoaded(status),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Probes the Strata CLI for the Engines page row.
    pub(crate) fn refresh_strata_status(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.strata_status().await {
                Ok(status) => Message::StrataStatusLoaded(status),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Starts `ollama serve` and refreshes the row afterwards.
    pub(crate) fn start_ollama(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.start_ollama().await {
                Ok((running, models)) => Message::OllamaStatusLoaded((true, running, models)),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::EngineBusy(false), cx)
            });
        })
        .detach();
    }

    /// Connects the active engine to the local Ollama (first model).
    pub(crate) fn connect_ollama(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.connect_ollama().await {
                Ok(label) => Message::EngineLabel(label),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::EngineBusy(false), cx)
            });
        })
        .detach();
    }

    /// Reloads the Monitor log view.
    pub(crate) fn refresh_event_log(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.event_log().await {
                Ok(events) => Message::EventLogLoaded(events),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Renders one non-tool message: user bubble (right), assistant text or
    /// a quiet system note, plus the action row and the usage stats.
    pub(crate) fn message_row(
        &self,
        message: &tessari_chat_core::chats::ChatMessage,
        index: usize,
        chat: &tessari_chat_core::chats::Chat,
        theme: &crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = theme.colors;
        let is_user = message.role() == tessari_chat_core::chats::Role::User;
        let message_id = message.id();
        let collapsed = self.state.collapsed_messages.contains(&message_id);
        let preview: String = message
            .content()
            .chars()
            .take(90)
            .collect::<String>()
            .trim_end()
            .to_string();
        // User messages sit on the right as framed
        // bubbles; agent messages are plain text on the
        // left (they run close together with tool cards).
        let mut bubble = div()
            .id(gpui::SharedString::from(format!("msg-{}", message.id())))
            .debug_selector(move || format!("msg-bubble-{message_id}"))
            .role(gpui::Role::Button)
            .cursor_pointer()
            .px_4()
            .py_3()
            .w_full()
            .text_size(px(self.state.app_settings.chat_font_size.px()));
        if is_user {
            bubble = bubble
                .rounded(px(theme.radius_card))
                .bg(t.accent)
                .text_color(t.text_on_accent);
        } else {
            bubble = bubble.text_color(t.text_primary);
        }
        let bubble = bubble
            .child(if collapsed {
                gpui::StyledText::new(format!("{preview}…")).into_any_element()
            } else {
                gpui::InteractiveText::new(
                    gpui::SharedString::from(format!("msg-text-{message_id}")),
                    gpui::StyledText::new(message.content().to_string()),
                )
                .into_any_element()
            })
            .children(
                (!collapsed)
                    .then(|| {
                        message
                            .attachments()
                            .iter()
                            .map(|path| attachment_element(path, theme))
                            .collect::<Vec<_>>()
                    })
                    .into_iter()
                    .flatten(),
            )
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.dispatch(Message::ToggleMessageCollapsed(message_id), cx);
            }));
        let mut column = v_flex().gap(px(2.0)).child(bubble);
        if !collapsed {
            let is_assistant = message.role() == tessari_chat_core::chats::Role::Assistant;
            let copy_id = gpui::SharedString::from(format!("copy-{message_id}"));
            let retry_id = gpui::SharedString::from(format!("retry-{message_id}"));
            let mut actions = h_flex()
                .w_full()
                .gap(px(theme.space_3))
                .items_center()
                .text_sm()
                .text_color(t.text_secondary)
                .child(
                    div()
                        .id(copy_id)
                        .role(gpui::Role::Button)
                        .aria_label("Copy message")
                        .cursor_pointer()
                        .child("\u{29c9}")
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            this.copy_message(message_id, cx);
                        })),
                )
                .child(
                    div()
                        .id(retry_id)
                        .role(gpui::Role::Button)
                        .aria_label(if is_assistant {
                            "Retry reply"
                        } else {
                            "Send message again"
                        })
                        .cursor_pointer()
                        .child("\u{27f3}")
                        .on_click(cx.listener(move |this, _event, window, cx| {
                            this.resend_message(message_id, window, cx);
                        })),
                );
            if !is_assistant {
                // The user bubble hugs the right edge —
                // its actions must sit under it, not on
                // the far left of the window.
                actions = actions.justify_end();
            }
            column = column.child(actions);
            if is_assistant {
                if let (Some(prompt), Some(completion)) =
                    (message.prompt_tokens(), message.completion_tokens())
                {
                    // Elapsed: from the nearest preceding user
                    // message to this one (generation time).
                    let elapsed_millis = chat.messages()[..index]
                        .iter()
                        .rev()
                        .find(|earlier| earlier.role() == tessari_chat_core::chats::Role::User)
                        .and_then(|earlier| {
                            message
                                .created_at()
                                .duration_since(earlier.created_at())
                                .ok()
                        })
                        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX));
                    let total = prompt.saturating_add(completion);
                    let stats = match elapsed_millis {
                        Some(elapsed) if elapsed > 0 => format!(
                            "{} · {:.1} tok/s · {}",
                            format_count(total),
                            completion as f64 / (elapsed as f64 / 1000.0),
                            format_elapsed(elapsed)
                        ),
                        _ => format!("{} tok", format_count(total)),
                    };
                    column =
                        column.child(div().text_xs().text_color(t.text_secondary).child(stats));
                }
            }
        }
        column.into_any_element()
    }

    /// Makes the engine the default GGUF runner (Engines page radio).
    pub(crate) fn set_gguf_engine(&mut self, id: String, cx: &mut Context<Self>) {
        let mut settings = self.state.app_settings.clone();
        settings.gguf_engine = id;
        self.dispatch(Message::AppSettingsChanged(settings), cx);
    }

    /// W-X5 notice: the last prompt crossed the configured context threshold.
    /// ExpandWindow additionally offers the one-click reload with a doubled
    /// window; CompactHistory reports that the history was compacted.
    pub(crate) fn live_turn_status_bar(
        &self,
        theme: &crate::theme::Theme,
    ) -> Option<gpui::AnyElement> {
        if self.state.streaming.is_none() && self.state.context_window.filter(|w| *w > 0).is_none()
        {
            return None;
        }
        let t = theme.colors;
        let mut col = v_flex()
            .id("live-turn-status-bar")
            .debug_selector(|| "live-turn-status-bar".to_string())
            .w_full()
            .gap(px(theme.space_1))
            .px_3()
            .py_2()
            .rounded(px(theme.radius_interactive))
            .border_1()
            .border_color(t.border)
            .bg(t.surface_raised);

        if let Some(reply) = self.state.streaming.as_ref() {
            let now = now_millis();
            let elapsed = now.saturating_sub(reply.started_millis);
            let has_pending_call = !reply.live_drafts.is_empty()
                || reply.live_segments.iter().any(|s| match s {
                    crate::tool_blocks::live::LiveSegment::Tools { calls, .. } => calls
                        .iter()
                        .any(|c| c.status == crate::tool_blocks::CallStatus::Pending),
                    _ => false,
                });
            let phase = if has_pending_call {
                "Working tools\u{2026}"
            } else {
                "Thinking\u{2026}"
            };
            let tok_label = if reply.tokens > reply.reported_completion_tokens {
                format!("~{} tokens", format_count(reply.tokens))
            } else {
                format!("{} tokens", format_count(reply.tokens))
            };
            col = col.child(
                div()
                    .id("live-turn-phase-status")
                    .role(gpui::Role::Status)
                    .text_xs()
                    .text_color(t.text_primary)
                    .child(format!(
                        "{phase}  \u{b7}  {:.1} tok/s  \u{b7}  {}  \u{b7}  {tok_label}",
                        reply.tokens_per_second(now),
                        format_elapsed(elapsed),
                    )),
            );
        }

        if let Some(window) = self.state.context_window.filter(|w| *w > 0) {
            let (used, estimated) = if let Some(reply) = self.state.streaming.as_ref() {
                if reply.prompt_tokens > 0 {
                    (reply.prompt_tokens, false)
                } else if self.state.session_tokens.0 > 0 {
                    (self.state.session_tokens.0, false)
                } else {
                    let est = crate::tool_blocks::live::estimate_tokens(&reply.text)
                        .saturating_add(crate::tool_blocks::live::estimate_tokens(&reply.reasoning))
                        .max(1);
                    (est, true)
                }
            } else if let Some((p, _)) = self.state.last_usage {
                (p, false)
            } else {
                (
                    self.state.session_tokens.0.max(1),
                    self.state.session_tokens.0 == 0,
                )
            };
            let pct = (used.saturating_mul(100) / window.max(1)).min(100);
            let used_str = if estimated {
                format!("~{}", format_count(used))
            } else {
                format_count(used)
            };
            let label = format!("Context: {used_str} / {} ({pct}%)", format_count(window));
            let pct_u16 = u16::try_from(pct).unwrap_or(100);
            let fill_w = f32::from(pct_u16) * 0.96;
            col = col.child(
                h_flex()
                    .id("live-context-meter")
                    .debug_selector(|| "live-context-meter".to_string())
                    .role(gpui::Role::Meter)
                    .aria_label(label.clone())
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(theme.space_3))
                    .child(div().text_xs().text_color(t.text_secondary).child(label))
                    .child(
                        div()
                            .w(px(96.0))
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(t.border)
                            .child(div().h_full().w(px(fill_w)).rounded(px(2.0)).bg(t.accent)),
                    ),
            );
        }
        Some(col.into_any_element())
    }

    pub(crate) fn context_notice_bar(
        &self,
        theme: &crate::theme::Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme.colors;
        let notice = self.state.context_notice;
        h_flex().w_full().children(notice.map(|(used_pct, action)| {
            let text = match action {
                crate::app_settings::ContextFillAction::ExpandWindow => {
                    format!("Context is {used_pct}% full — reload with a doubled window?")
                }
                crate::app_settings::ContextFillAction::CompactHistory if used_pct == 0 => {
                    "History compacted into a summary (/compact)".to_string()
                }
                crate::app_settings::ContextFillAction::CompactHistory => format!(
                    "Context is {used_pct}% full — older messages were compacted into a summary"
                ),
                crate::app_settings::ContextFillAction::NotifyOnly => {
                    format!("Context is {used_pct}% full")
                }
            };
            let row = h_flex()
                .w_full()
                .items_center()
                .gap(px(theme.space_3))
                .rounded(px(theme.radius_interactive))
                .border_1()
                .border_color(t.accent)
                .px_3()
                .py_2()
                .bg(t.surface_raised)
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(t.text_primary)
                        .child(text),
                );
            let row = if action == crate::app_settings::ContextFillAction::ExpandWindow {
                row.child(
                    Button::new("context-expand")
                        .primary()
                        .child("Expand window")
                        .on_click(cx.listener(|this, _event, _window, cx| {
                            this.expand_context_window(cx);
                        })),
                )
            } else {
                row
            };
            row.into_any_element()
        }))
    }

    /// W-X5 ExpandWindow: reloads the loaded model with the saved launch
    /// settings, doubling the context window.
    pub(crate) fn expand_context_window(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.state.loaded_model_path.clone() else {
            return;
        };
        self.dispatch(Message::ModelLoadStarted(path.clone()), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.load_model_settings(path.clone()).await {
                Ok(Some(settings)) => {
                    let context_k = settings.context_k.saturating_mul(2).max(8);
                    let accelerators = Accelerators {
                        gpu_layers: settings.gpu_layers,
                        threads: settings.threads,
                        mlock: settings.mlock,
                        drafter: settings.draft_model_path.clone().map(|model| {
                            tessari_chat_core::engines::DrafterSpec {
                                model,
                                draft_tokens: settings.draft_max_tokens,
                            }
                        }),
                        draft_tokens: settings.draft_max_tokens,
                        kv_cache: settings.kv_cache,
                        flash_attn: settings.flash_attn,
                        ssd_spill: settings.ssd_spill,
                        moe_cache_mib: settings.moe_cache_mib,
                        experts_in_ram: settings.experts_in_ram,
                        dflash2: settings.dflash2,
                    };
                    let preset = settings.preset;
                    let mut saved = settings;
                    saved.context_k = context_k;
                    let _ = store.save_model_settings(path.clone(), saved).await;
                    match store
                        .load_model(path, preset, u64::from(context_k) * 1024, accelerators)
                        .await
                    {
                        Ok(label) => Message::ModelLoadFinished(label),
                        Err(error) => Message::Error(error),
                    }
                }
                _ => Message::Error("no saved launch settings for the loaded model".to_string()),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            let window = store.context_window().await;
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::ContextWindow(window), cx)
            });
        })
        .detach();
    }

    /// Installs (or updates to) a build; the registry reloads on completion.
    pub(crate) fn install_engine(&mut self, tag: String, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.install_engine(tag).await {
                Ok(engines) => Message::EnginesLoaded(engines),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Removes an engine; the registry reloads on completion.
    pub(crate) fn remove_engine(&mut self, id: String, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        // Removing the preferred GGUF provider must not leave a dangling
        // default: fall back to stock llama.cpp.
        if self.state.app_settings.gguf_engine == id {
            super::RootView::set_gguf_engine(self, "llama.cpp".to_string(), cx);
        }
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.remove_engine(id).await {
                Ok(engines) => Message::EnginesLoaded(engines),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Registers the remote endpoint typed on the Engines page.
    pub(crate) fn save_remote_engine(&mut self, cx: &mut Context<Self>) {
        let url = self.remote_url_input.read(cx).value().trim().to_string();
        let model = self.remote_model_input.read(cx).value().trim().to_string();
        if url.is_empty() || model.is_empty() {
            return;
        }
        let host = url
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .trim_end_matches('/');
        let id = format!("{host}|{model}");
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.save_remote_engine(id, url, model).await {
                Ok(engines) => Message::EnginesLoaded(engines),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Points the active engine slot at a registered remote endpoint.
    pub(crate) fn connect_remote_engine(&mut self, id: String, cx: &mut Context<Self>) {
        self.dispatch(Message::EngineBusy(true), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.connect_remote_engine(id).await {
                Ok(label) => Message::EngineLabel(label),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    fn reload_chats(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let settings = store.load_app_settings().await;
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::AppSettingsLoaded(settings), cx)
            });
        })
        .detach();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.load_chats().await;
            let message = match result {
                Ok(chats) => Message::ChatsLoaded(chats),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    pub(crate) fn refresh_context_window(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let window = store.context_window().await;
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::ContextWindow(window), cx)
            });
        })
        .detach();
    }

    fn reload_projects(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.load_projects().await;
            let message = match result {
                Ok(projects) => Message::ProjectsLoaded(projects),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    pub(crate) fn new_chat(
        &mut self,
        _: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_chat_in(None, window, cx);
    }

    /// Opens a new conversation, optionally inside a project, and shows it.
    pub(crate) fn new_chat_in(
        &mut self,
        project_id: Option<ProjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch(Message::NewChat, cx);
        self.dispatch(Message::Nav(crate::app::NavSection::Chats), cx);
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.create_chat(project_id).await {
                Ok(chat) => Message::ChatUpserted(chat),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Deletes a conversation from storage and the sidebar.
    pub(crate) fn delete_chat(&mut self, chat_id: ChatId, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.delete_chat(chat_id).await {
                Ok(()) => Message::ChatDeleted(chat_id),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Deletes a project from storage; its chats become ungrouped.
    pub(crate) fn delete_project(&mut self, project_id: ProjectId, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.delete_project(project_id).await {
                Ok(()) => Message::ProjectDeleted(project_id),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Starts inline-renaming a sidebar item with the shared rename input.
    pub(crate) fn begin_rename(
        &mut self,
        subject: RenameSubject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match subject {
            RenameSubject::Chat(id) => self
                .state
                .chats
                .iter()
                .find(|chat| chat.id() == id)
                .map(|chat| chat.title().to_string()),
            RenameSubject::Project(id) => self
                .state
                .projects
                .iter()
                .find(|project| project.id() == id)
                .map(|project| project.name().to_string()),
        };
        let Some(current) = current else { return };
        self.rename_input.update(cx, |input, cx| {
            input.set_value(current, window, cx);
            input.focus(window, cx);
        });
        self.dispatch(Message::StartRename(subject), cx);
    }

    /// Applies the rename input to the sidebar item being renamed.
    pub(crate) fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(subject) = self.state.renaming else {
            return;
        };
        let name = self.rename_input.read(cx).value().trim().to_string();
        self.rename_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if name.is_empty() {
            self.dispatch(Message::CancelRename, cx);
            return;
        }
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match subject {
                RenameSubject::Chat(id) => match store.rename_chat(id, name).await {
                    Ok(chat) => Message::ChatUpserted(chat),
                    Err(error) => Message::Error(error),
                },
                RenameSubject::Project(id) => match store.rename_project(id, name).await {
                    Ok(project) => Message::ProjectUpserted(project),
                    Err(error) => Message::Error(error),
                },
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Cancels an in-progress inline rename.
    pub(crate) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Message::CancelRename, cx);
    }

    /// Executes the deletion the modal dialog confirmed.
    pub(crate) fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(subject) = self.state.confirm_delete.clone() else {
            return;
        };
        self.dispatch(Message::CancelDelete, cx);
        match subject {
            DeleteSubject::Chat(id) => self.delete_chat(id, cx),
            DeleteSubject::Project(id) => self.delete_project(id, cx),
            DeleteSubject::Model(path) => self.delete_model(path, cx),
        }
    }

    /// Opens the native folder picker and stores the choice on the chat.
    pub(crate) fn pick_working_folder(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.state.current_chat().cloned() else {
            return;
        };
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the chat's working folder".into()),
        });
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(mut paths))) => paths.pop(),
                _ => None,
            };
            let Some(path) = picked else { return };
            let message = match store
                .set_chat_working_dir(chat.id(), path.to_string_lossy().into_owned())
                .await
            {
                Ok(chat) => Message::ChatUpserted(chat),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Opens the native file picker (multiple allowed) and stages every
    /// picked file/photo as a composer attachment.
    pub(crate) fn pick_attachments(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add files or photos".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(paths))) => paths,
                _ => Vec::new(),
            };
            for path in picked {
                let path = path.to_string_lossy().into_owned();
                let _ = this.update(&mut *cx, |this, cx| {
                    this.dispatch(Message::AddDraftAttachment(path), cx)
                });
            }
        })
        .detach();
    }

    /// Opens the native directory picker and stages the picked folder as a
    /// composer attachment.
    pub(crate) fn pick_attachment_folder(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(paths))) => paths,
                _ => Vec::new(),
            };
            for path in picked {
                let path = path.to_string_lossy().into_owned();
                let _ = this.update(&mut *cx, |this, cx| {
                    this.dispatch(Message::AddDraftAttachment(path), cx)
                });
            }
        })
        .detach();
    }

    /// Reveals the chat's working folder in the system file manager.
    pub(crate) fn open_working_folder(&mut self, dir: String, cx: &mut Context<Self>) {
        cx.open_url(&format!("file://{dir}"));
    }

    /// Re-scans the skill folders and reloads the registry.
    pub(crate) fn refresh_skills(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.refresh_skills().await {
                Ok(skills) => Message::SkillsLoaded(skills),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Imports a .zip / .skill / SKILL.md file into the skills folder.
    pub(crate) fn import_skill(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a .zip, .skill or SKILL.md file".into()),
        });
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(mut paths))) => paths.pop(),
                _ => None,
            };
            let Some(path) = picked else { return };
            let message = match store
                .import_skill(path.to_string_lossy().into_owned())
                .await
            {
                Ok(skills) => Message::SkillsLoaded(skills),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Registers a custom skill folder (SKILL.md inside).
    pub(crate) fn register_custom_skill(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the folder that contains SKILL.md".into()),
        });
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(mut paths))) => paths.pop(),
                _ => None,
            };
            let Some(path) = picked else { return };
            let message = match store
                .register_custom_skill(path.to_string_lossy().into_owned())
                .await
            {
                Ok(skills) => Message::SkillsLoaded(skills),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Runs the online catalog search from the search box.
    pub(crate) fn run_catalog_search(&mut self, cx: &mut Context<Self>) {
        if self.state.catalog_tab == crate::model_tabs::ModelTab::Strata {
            cx.notify();
            return;
        }
        let query = self.catalog_search_input.read(cx).value().to_string();
        let author = if self.state.catalog_tab == crate::model_tabs::ModelTab::TessariAi {
            Some("tessari-ai".to_string())
        } else {
            None
        };
        self.dispatch(Message::CatalogSearchStarted, cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.search_catalog_author(author, &query).await {
                Ok(results) => Message::CatalogSearched(results),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Loads (or refreshes) the official Strata catalog on a background worker.
    pub(crate) fn load_strata_catalog(&mut self, cx: &mut Context<Self>) {
        if self.state.strata_catalog_loading {
            return;
        }
        self.dispatch(Message::StrataCatalogLoading, cx);
        let store = self.store.clone();
        cx.spawn(
            async move |this, cx| match store.list_strata_catalog().await {
                Ok(rows) => {
                    let _ = this.update(&mut *cx, |this, cx| {
                        this.dispatch(Message::StrataCatalogLoaded(rows), cx)
                    });
                }
                Err(error) => {
                    let _ = this.update(&mut *cx, |this, cx| {
                        this.dispatch(Message::StrataCatalogLoaded(Vec::new()), cx);
                        this.dispatch(Message::Error(error), cx);
                    });
                }
            },
        )
        .detach();
    }

    /// Starts an official full Strata model download into `models/strata/<model>`.
    pub(crate) fn download_strata_row(
        &mut self,
        row: crate::model_tabs::StrataCatalogRow,
        cx: &mut Context<Self>,
    ) {
        let key = format!("strata/{}", row.catalog_id);
        self.dispatch(
            Message::DownloadStarted {
                key: key.clone(),
                file_name: row.catalog_id.clone(),
                engine: "Strata".to_string(),
            },
            cx,
        );
        let store = self.store.clone();
        let task_key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut stream = store.download_strata_model(
                row.family,
                row.model,
                row.catalog_id,
                row.download_bytes,
            );
            use futures::StreamExt;
            while let Some(event) = stream.next().await {
                let message = match event {
                    Ok(DownloadEvent::Total { total }) => Message::DownloadTotal {
                        key: task_key.clone(),
                        total,
                    },
                    Ok(DownloadEvent::Progress { downloaded }) => Message::DownloadProgress {
                        key: task_key.clone(),
                        downloaded,
                    },
                    Ok(DownloadEvent::Finished) => Message::DownloadFinished {
                        key: task_key.clone(),
                    },
                    Err(error) => Message::Error(error),
                };
                let done = matches!(
                    message,
                    Message::DownloadFinished { .. } | Message::Error(_)
                );
                let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
                if done {
                    break;
                }
            }
            let _ = this.update(&mut *cx, |this, cx| this.reload_models(cx));
            let refreshed = store.list_strata_catalog().await;
            let _ = this.update(&mut *cx, |this, cx| {
                if let Ok(rows) = refreshed {
                    this.dispatch(Message::StrataCatalogLoaded(rows), cx);
                }
                this.download_tasks.remove(&task_key);
            });
        });
        self.download_tasks.insert(key, task);
    }

    /// Expands a catalog repo and loads its GGUF file list.
    pub(crate) fn select_catalog_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        if self.state.catalog_selected.as_deref() == Some(repo.as_str()) {
            // Clicking the expanded row collapses it back.
            let message = Message::CatalogSearched(self.state.catalog_results.clone());
            self.dispatch(message, cx);
            return;
        }
        self.dispatch(Message::SelectCatalogRepo(repo.clone()), cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.catalog_files(&repo).await {
                Ok(files) => Message::CatalogFilesLoaded(files),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Starts downloading one catalog file into the app's models directory.
    pub(crate) fn download_catalog_file(
        &mut self,
        repo: String,
        file: String,
        cx: &mut Context<Self>,
    ) {
        let file_name = std::path::Path::new(&file)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| file.clone());
        let key = format!("{repo}/{file}");
        let engine = engine_for_file(&file);
        self.dispatch(
            Message::DownloadStarted {
                key: key.clone(),
                file_name,
                engine,
            },
            cx,
        );
        let is_tessari_ai = self.state.catalog_tab == crate::model_tabs::ModelTab::TessariAi;
        let store = self.store.clone();
        let task_key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut stream = if is_tessari_ai {
                store.download_tessari_ai_model(&repo, file)
            } else {
                store.download_model(&repo, file)
            };
            use futures::StreamExt;
            while let Some(event) = stream.next().await {
                let message = match event {
                    Ok(DownloadEvent::Total { total }) => Message::DownloadTotal {
                        key: task_key.clone(),
                        total,
                    },
                    Ok(DownloadEvent::Progress { downloaded }) => Message::DownloadProgress {
                        key: task_key.clone(),
                        downloaded,
                    },
                    Ok(DownloadEvent::Finished) => Message::DownloadFinished {
                        key: task_key.clone(),
                    },
                    Err(error) => Message::Error(error),
                };
                let done = matches!(
                    message,
                    Message::DownloadFinished { .. } | Message::Error(_)
                );
                let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
                if done {
                    break;
                }
            }
            // The new file must show up in the Downloaded list.
            let _ = this.update(&mut *cx, |this, cx| this.reload_models(cx));
            // The task finished on its own; drop the handle from the map.
            let _ = this.update(&mut *cx, |this, _cx| {
                this.download_tasks.remove(&task_key);
            });
        });
        self.download_tasks.insert(key, task);
    }

    /// Cancels a running download: dropping the forwarding task drops the
    /// store stream, which aborts the download; the row leaves the list.
    pub(crate) fn cancel_download(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(task) = self.download_tasks.remove(key) {
            drop(task);
        }
        self.dispatch(
            Message::DownloadCancelled {
                key: key.to_string(),
            },
            cx,
        );
    }

    /// Sends the draft and streams the assistant reply.
    fn send(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.send_draft(window, cx);
    }

    /// Jumps to the bottom of the chat and re-enables auto-follow.
    pub(crate) fn jump_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.stick_to_bottom = true;
        self.messages_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Copies a message's text to the clipboard.
    pub(crate) fn copy_message(
        &mut self,
        message_id: tessari_chat_types::MessageId,
        cx: &mut Context<Self>,
    ) {
        let text = self
            .state
            .chats
            .iter()
            .flat_map(|chat| chat.messages().iter())
            .find(|message| message.id() == message_id)
            .map(|message| message.content().to_string());
        if let Some(text) = text {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            self.dispatch(Message::ShowCopyToast, cx);
            let seq = self.state.copy_toast_seq;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1500))
                    .await;
                let _ = this.update(&mut *cx, |this, cx| {
                    this.dispatch(Message::HideCopyToast(seq), cx)
                });
            })
            .detach();
        }
    }

    /// Sends a message's text again: the user message itself, or the user turn preceding an assistant reply.
    pub(crate) fn resend_message(
        &mut self,
        message_id: tessari_chat_types::MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_text = self
            .state
            .chats
            .iter()
            .find_map(|chat| crate::app::resend_target_text(chat.messages(), message_id));
        let Some(content) = target_text else {
            return;
        };
        self.composer
            .update(cx, |input, cx| input.set_value(content, window, cx));
        self.dispatch(
            Message::DraftChanged(self.composer.read(cx).value().to_string()),
            cx,
        );
        self.send_draft(window, cx);
    }

    /// Shared send path for the button and the Cmd+Enter shortcut.
    fn send_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.state.draft.trim().to_string();
        if draft.is_empty() {
            return;
        }
        let chat_id = self
            .state
            .current
            .or_else(|| self.state.chats.first().map(|chat| chat.id()));
        // Slash-commands: built-ins plus every registered skill
        // (`/{skill_name} {args}` — the palette advertises the same set).
        let skill_names: Vec<String> = self
            .state
            .skills
            .iter()
            .map(|skill| skill.name.clone())
            .collect();
        let plugin_cmd_names: Vec<String> = self
            .plugin_commands
            .iter()
            .map(|c| c.name.clone())
            .collect();
        match crate::commands_plugin::parse_with_plugin_commands(
            &draft,
            &skill_names,
            &plugin_cmd_names,
        ) {
            Ok(Some(crate::commands::ComposerCommand::Compact)) => {
                self.composer
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.dispatch(Message::DraftChanged(String::new()), cx);
                let store = self.store.clone();
                cx.spawn(async move |this, cx| {
                    let message = match chat_id {
                        Some(id) => match store.compact_chat(id).await {
                            Ok(true) => Message::ContextFill {
                                used_pct: 0,
                                action: crate::app_settings::ContextFillAction::CompactHistory,
                            },
                            Ok(false) => {
                                Message::Error("nothing to compact in this chat yet".to_string())
                            }
                            Err(error) => Message::Error(error),
                        },
                        None => Message::Error("no chat to compact".to_string()),
                    };
                    let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
                })
                .detach();
                return;
            }
            Ok(Some(crate::commands::ComposerCommand::Skill { name, args })) => {
                if let Some(canon) =
                    crate::skill_toggle::disabled_skill_match(&self.state.skills, &name)
                {
                    self.composer
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    self.dispatch(Message::DraftChanged(String::new()), cx);
                    self.close_palette_popup();
                    self.dispatch(
                        Message::SkillStatusNotice(Some(
                            crate::skill_toggle::disabled_skill_notice(&canon),
                        )),
                        cx,
                    );
                    return;
                }
                self.composer
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.dispatch(Message::DraftChanged(String::new()), cx);
                let store = self.store.clone();
                cx.spawn(async move |this, cx| {
                    let message = match store.skill_markdown(name).await {
                        Ok((canonical, text)) => {
                            if args.trim().is_empty() {
                                // Load only: persist the skill into the chat
                                // so it applies to the whole conversation.
                                let outcome = async {
                                    let id = match chat_id {
                                        Some(id) => id,
                                        None => store.create_chat(None).await?.id(),
                                    };
                                    store.inject_skill(id, canonical, text).await
                                };
                                match outcome.await {
                                    Ok(chat) => Message::ChatUpserted(chat),
                                    Err(error) => Message::Error(error),
                                }
                            } else {
                                // Load for this request: instructions ride the
                                // stream, args go as the user message.
                                let _ = this.update(&mut *cx, |this, cx| {
                                    this.dispatch(Message::DraftChanged(args.clone()), cx);
                                    this.enqueue_or_begin(
                                        chat_id,
                                        args.clone(),
                                        Vec::new(),
                                        Some((canonical, text)),
                                        cx,
                                    );
                                });
                                return;
                            }
                        }
                        Err(error) => Message::Error(error),
                    };
                    let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
                })
                .detach();
                return;
            }
            Ok(Some(crate::commands::ComposerCommand::PluginCommand { name, args })) => {
                self.composer
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.dispatch(Message::DraftChanged(String::new()), cx);
                self.close_palette_popup();
                let store = self.store.clone();
                cx.spawn(async move |this, cx| {
                    match store.render_plugin_command(name, args).await {
                        Ok(expanded) => {
                            let _ = this.update(&mut *cx, |this, cx| {
                                this.enqueue_or_begin(chat_id, expanded, Vec::new(), None, cx);
                            });
                        }
                        Err(error) => {
                            let _ = this.update(&mut *cx, |this, cx| {
                                this.dispatch(Message::Error(error), cx)
                            });
                        }
                    }
                })
                .detach();
                return;
            }
            Ok(Some(crate::commands::ComposerCommand::Mcp(action))) => {
                self.composer
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.dispatch(Message::DraftChanged(String::new()), cx);
                self.close_palette_popup();
                match action {
                    crate::commands::McpSlashAction::List => self.open_mcp_page(cx),
                    crate::commands::McpSlashAction::Status => self.run_mcp_status_notice(cx),
                    crate::commands::McpSlashAction::TestAll => {
                        self.test_mcp(crate::mcp_state::McpTestTarget::All, cx);
                    }
                    crate::commands::McpSlashAction::TestOne(name) => {
                        self.test_mcp(crate::mcp_state::McpTestTarget::Name(name), cx);
                    }
                }
                return;
            }
            Ok(None) => {}
            Err(error) => {
                if draft.split_whitespace().next() == Some("/mcp") {
                    self.dispatch(Message::McpStatusNotice(Some(error)), cx);
                } else {
                    self.dispatch(Message::Error(error), cx);
                }
                return;
            }
        }
        // Normal message: clear the input (queued or sent, input clears the same way).
        let attachments = std::mem::take(&mut self.state.draft_attachments);
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.dispatch(Message::DraftChanged(String::new()), cx);
        self.enqueue_or_begin(chat_id, draft, attachments, None, cx);
    }

    /// Enqueues into the target chat's FIFO when a turn is busy, else sends now.
    fn enqueue_or_begin(
        &mut self,
        chat_id: Option<ChatId>,
        text: String,
        attachments: Vec<String>,
        skill: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let busy = self.state.streaming.is_some() || self.active_turn_chat.is_some();
        if busy {
            if let Some(target) = chat_id.or(self.active_turn_chat) {
                self.send_queue.enqueue(target, text, attachments, skill);
                cx.notify();
                return;
            }
        }
        self.begin_reply_for(chat_id, text, attachments, skill, cx);
    }

    /// Starts one turn for an explicit `chat_id` and text (never re-reads current draft).
    fn begin_reply_for(
        &mut self,
        chat_id: Option<ChatId>,
        draft: String,
        attachments: Vec<String>,
        skill: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let mode = self.state.mode;
        let effort = self.state.effort;
        self.turn_cancel_kind = TurnCancelKind::Normal;
        if let Some(id) = chat_id {
            self.active_turn_chat = Some(id);
        }
        self.stick_to_bottom = true;
        let viewing_target = self.state.current == chat_id;
        self.state.pending_attachments = attachments.clone();
        if viewing_target {
            self.dispatch(Message::PendingUser(Some(draft.clone())), cx);
        }
        let skill = skill.or_else(|| self.pending_skill.take());
        self.reply_gen = self.reply_gen.saturating_add(1);
        let gen = self.reply_gen;
        cx.spawn(async move |this, cx| {
            let chat_id = match chat_id {
                Some(id) => id,
                None => match store.create_chat(None).await {
                    Ok(chat) => chat.id(),
                    Err(error) => {
                        let _ = this.update(&mut *cx, |this, cx| {
                            this.dispatch(Message::Error(error), cx)
                        });
                        return;
                    }
                },
            };
            let store = store.clone();
            let _ = this.update(&mut *cx, |this, cx| {
                this.active_turn_chat = Some(chat_id);
                this.dispatch(Message::ReplyStarted, cx)
            });
            let mut stream = store.stream_reply(chat_id, draft, attachments, mode, effort, skill);
            use futures::StreamExt;
            let mut saw_error = false;
            while let Some(event) = stream.next().await {
                let (message, is_error) = stream_event_to_message(event);
                if is_error {
                    saw_error = true;
                }
                let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
            }
            let _ = this.update(&mut *cx, |this, cx| {
                this.finish_turn_quiesced(gen, chat_id, saw_error, cx)
            });
        })
        .detach();
    }

    pub(crate) fn queue_toggle_collapse(&mut self, cx: &mut Context<Self>) {
        let next = !self.send_queue.collapsed();
        self.send_queue.set_collapsed(next);
        cx.notify();
    }

    pub(crate) fn queue_item_action(
        &mut self,
        kind: QueueActionKind,
        item_id: u64,
        cx: &mut Context<Self>,
    ) {
        if let Some(cid) = self
            .state
            .current
            .or_else(|| self.state.chats.first().map(|c| c.id()))
        {
            self.queue_action_for_chat(kind, item_id, cid, cx);
        }
    }

    pub(crate) fn queue_action_for_chat(
        &mut self,
        kind: QueueActionKind,
        item_id: u64,
        chat_id: ChatId,
        cx: &mut Context<Self>,
    ) {
        let busy = self.state.streaming.is_some() || self.active_turn_chat.is_some();
        let effs = match kind {
            QueueActionKind::Delete => {
                self.send_queue.delete(chat_id, item_id);
                Vec::new()
            }
            QueueActionKind::SendAll => self.send_queue.send_all(chat_id, busy),
            QueueActionKind::SendUpTo => self.send_queue.send_up_to(chat_id, item_id, busy),
            QueueActionKind::SendNow => {
                let out = self.send_queue.send_now(chat_id, item_id, busy);
                if out.contains(&QueueEffect::CancelActive) {
                    self.store.cancel_reply();
                    self.turn_cancel_kind = TurnCancelKind::SendNow;
                    self.dispatch(Message::ReplyFinished, cx);
                    if self.active_turn_chat.is_none() {
                        if let Some(QueueEffect::Start(item)) =
                            self.send_queue.on_turn_quiesced(chat_id, true)
                        {
                            self.launch_queued(item, cx);
                        }
                    }
                    cx.notify();
                    return;
                }
                out
            }
            QueueActionKind::Collapse | QueueActionKind::Expand => {
                self.queue_toggle_collapse(cx);
                return;
            }
        };
        for eff in effs {
            if let QueueEffect::Start(item) = eff {
                self.launch_queued(item, cx);
            }
        }
        cx.notify();
    }

    fn launch_queued(&mut self, item: QueuedItem, cx: &mut Context<Self>) {
        self.begin_reply_for(
            Some(item.chat_id),
            item.text,
            item.attachments,
            item.skill,
            cx,
        );
    }

    /// Runs ONLY at stream channel close (worker quiescence), never on early UI flags.
    pub(crate) fn finish_turn_quiesced(
        &mut self,
        gen: u64,
        chat_id: ChatId,
        saw_error: bool,
        cx: &mut Context<Self>,
    ) {
        self.dispatch(Message::ReplyFinished, cx);
        // Always reload persisted chats at worker quiescence: after an error the
        // in-memory list may still hold the turn-start snapshot (user + partial
        // ephemeral buffer cleared), hiding rounds that ARE saved in storage.
        self.reload_chats(cx);
        if self.reply_gen != gen {
            return;
        }
        self.active_turn_chat = None;
        let kind = std::mem::replace(&mut self.turn_cancel_kind, TurnCancelKind::Normal);
        if saw_error && kind != TurnCancelKind::SendNow {
            self.send_queue.pause_for_error(chat_id);
        }
        let advance = kind != TurnCancelKind::UserStop;
        if let Some(QueueEffect::Start(item)) = self.send_queue.on_turn_quiesced(chat_id, advance) {
            self.launch_queued(item, cx);
            return;
        }
        let viewing = self.state.current;
        if let Some(cur) = viewing {
            if cur != chat_id {
                if let Some(QueueEffect::Start(item)) =
                    self.send_queue.kick_if_idle(cur, false).into_iter().next()
                {
                    self.launch_queued(item, cx);
                }
            }
        }
    }
}

fn composer_bar(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let current_chat = this.state.current_chat().cloned();
    v_flex()
        .id("composer-card")
        .debug_selector(|| "composer-card".to_string())
        .relative()
        .on_drop(
            cx.listener(|this, event: &gpui::ExternalPaths, _window, cx| {
                for path in event.paths() {
                    this.dispatch(
                        Message::AddDraftAttachment(path.to_string_lossy().into_owned()),
                        cx,
                    );
                }
            }),
        )
        .w_full()
        .rounded(px(theme.radius_composer))
        .bg(t.surface_raised)
        .border_1()
        .border_color(t.border)
        .p_3()
        .gap(px(theme.space_2))
        .capture_action(cx.listener(|this, _: &MoveUp, _window, cx| {
            if this.palette_open {
                this.move_palette_selection(crate::commands::PaletteKey::Up, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &MoveDown, _window, cx| {
            if this.palette_open {
                this.move_palette_selection(crate::commands::PaletteKey::Down, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
            if this.palette_open {
                cx.stop_propagation();
                this.handle_palette_escape(window, cx);
            }
        }))
        .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
            if this.palette_open {
                cx.stop_propagation();
                this.handle_palette_tab(window, cx);
            }
        }))
        .capture_action(cx.listener(|this, action: &Enter, window, cx| {
            if action.secondary {
                cx.stop_propagation();
                this.send_draft(window, cx);
            } else if this.palette_open {
                cx.stop_propagation();
                this.handle_palette_enter(window, cx);
            }
        }))
        .child(folder_bar(this, current_chat.as_ref(), theme, cx))
        .children((!this.state.draft_attachments.is_empty()).then(|| {
            h_flex()
                .id("draft-attachments")
                .w_full()
                .gap(px(theme.space_2))
                .overflow_x_scroll()
                .children(
                    this.state
                        .draft_attachments
                        .iter()
                        .map(|path| staged_attachment_card(path, theme, cx).into_any_element()),
                )
        }))
        .child(
            h_flex()
                .relative()
                .gap(px(theme.space_2))
                .items_center()
                .child(
                    div()
                        .id("attach-chip")
                        .role(gpui::Role::Button)
                        .cursor_pointer()
                        .rounded(px(theme.radius_interactive))
                        .w(px(28.0))
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xl()
                        .text_color(t.text_secondary)
                        .child("\u{ff0b}")
                        .on_click(cx.listener(|this, _event, _window, cx| {
                            this.dispatch(Message::ToggleComposerMenu(ComposerMenu::Attach), cx);
                        })),
                )
                .child(composer_chip(
                    this,
                    theme,
                    cx,
                    "effort-chip",
                    ComposerMenu::Effort,
                    "\u{25cd}",
                    this.state.effort.label(),
                ))
                .child(composer_chip(
                    this,
                    theme,
                    cx,
                    "mode-chip",
                    ComposerMenu::Mode,
                    "\u{3df}",
                    this.state.mode.label(),
                )),
        )
        .children(if this.palette_open {
            let rows = this.palette_rows(cx);
            Some(super::command_palette_view::render_command_palette(
                &this.palette_search,
                &rows,
                this.palette_index,
                &this.palette_options_scroll,
                theme,
                cx,
            ))
        } else {
            None
        })
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(theme.space_2))
                .child(
                    div()
                        .id("composer-input-box")
                        .debug_selector(|| "composer-input".to_string())
                        .flex_1()
                        .min_w_0()
                        .child(
                            Textarea::new(&this.composer)
                                .appearance(false)
                                .text_color(t.text_primary)
                                .h(px(64.0))
                                .w_full(),
                        ),
                )
                .child(if this.state.streaming.is_some() {
                    round_action_button(
                        theme,
                        "stop-conversation",
                        t.surface_raised,
                        t.text_secondary,
                        "\u{25a0}",
                    )
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        // Truly interrupts the engine request; the worker
                        // persists whatever text already arrived.
                        this.store.cancel_reply();
                        this.turn_cancel_kind = TurnCancelKind::UserStop;
                        this.dispatch(Message::ReplyFinished, cx);
                    }))
                    .into_any_element()
                } else {
                    round_action_button(
                        theme,
                        "send-conversation",
                        t.accent,
                        t.text_on_accent,
                        "\u{27a4}",
                    )
                    .on_click(cx.listener(|this, event, window, cx| this.send(event, window, cx)))
                    .into_any_element()
                }),
        )
        .children(
            this.state
                .composer_menu
                .map(|menu| composer_menu(this, menu, theme, cx)),
        )
}

/// The round send/stop button of the input row.
fn round_action_button(
    _theme: &crate::theme::Theme,
    id: &'static str,
    bg: gpui::Hsla,
    fg: gpui::Hsla,
    glyph: &'static str,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .role(gpui::Role::Button)
        .cursor_pointer()
        .flex_none()
        .w(px(32.0))
        .h(px(32.0))
        .rounded(px(16.0))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .text_color(fg)
        .child(glyph)
}

/// One staged-attachment card above the tools row: image thumbnail or file
/// glyph, truncated name, trailing ✕ to remove.
fn staged_attachment_card(
    path: &str,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let file_name = std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let shown: String = file_name.chars().take(22).collect();
    let shown = if file_name.chars().count() > 22 {
        format!("{shown}…")
    } else {
        shown
    };
    let is_image = matches!(
        std::path::Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    );
    let staged = path.to_string();
    h_flex()
        .flex_none()
        .items_center()
        .gap(px(theme.space_2))
        .rounded(px(theme.radius_interactive))
        .px_2()
        .py_1()
        .bg(t.surface_hover)
        .child(if is_image {
            gpui::img(path.to_string())
                .w(px(28.0))
                .h(px(28.0))
                .rounded(px(theme.radius_interactive))
                .into_any_element()
        } else {
            div()
                .text_xl()
                .text_color(t.text_secondary)
                .child("\u{25a4}")
                .into_any_element()
        })
        .child(div().text_xs().text_color(t.text_secondary).child(shown))
        .child(
            div()
                .id(gpui::SharedString::from(format!("clear-{staged}")))
                .role(gpui::Role::Button)
                .cursor_pointer()
                .text_xs()
                .text_color(t.text_secondary)
                .child("\u{2715}")
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.dispatch(Message::RemoveDraftAttachment(staged.clone()), cx);
                })),
        )
}

/// One strata-style composer selector chip with a flat icon lead; clicking
/// opens its dropdown menu.
fn composer_chip(
    _this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
    id: &'static str,
    menu: crate::app::ComposerMenu,
    icon: &'static str,
    label: &'static str,
) -> impl IntoElement {
    let t = theme.colors;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .px_2p5()
        .py_1()
        .bg(t.surface_hover)
        .text_color(t.text_secondary)
        .child(super::icon_lead(icon, label))
        .on_click(cx.listener(move |this, _event, _window, cx| {
            this.dispatch(Message::ToggleComposerMenu(menu), cx);
        }))
}

/// Working-folder bar above the tools row (strata style): icon, label,
/// bold folder name; clicking picks a folder, "Open" reveals it in Finder.
fn folder_bar(
    this: &RootView,
    chat: Option<&tessari_chat_core::chats::Chat>,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let (name, dir) = match chat.and_then(|chat| chat.working_dir()) {
        Some(dir) => {
            let name = std::path::Path::new(dir)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| dir.to_string());
            (name, Some(dir.to_string()))
        }
        None => ("Select a folder".to_string(), None),
    };
    let row = h_flex()
        .w_full()
        .items_center()
        .gap(px(theme.space_2))
        .child(
            h_flex()
                .id("working-folder-bar")
                .role(gpui::Role::Button)
                .cursor_pointer()
                .flex_1()
                .min_w_0()
                .h(px(24.0))
                .items_center()
                .gap(px(theme.space_2))
                .child(
                    div()
                        .text_base()
                        .flex_none()
                        .text_color(t.text_secondary)
                        .child("\u{25a4}"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child("Working folder"),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_primary)
                        .child(match &dir {
                            Some(d) => d.clone(),
                            None => name.clone(),
                        }),
                )
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.pick_working_folder(cx);
                })),
        )
        .child(
            div()
                .relative()
                .flex_none()
                .child(super::worktree_strategy_view::render_strategy_chip(
                    this, theme, cx,
                ))
                .children(
                    (this.state.composer_menu == Some(crate::app::ComposerMenu::Strategy)).then(
                        || super::worktree_strategy_view::render_strategy_menu(this, theme, cx),
                    ),
                ),
        )
        .child(
            div()
                .relative()
                .flex_none()
                .child(super::ssh_location_view::render_location_chip(
                    this, theme, cx,
                ))
                .children(
                    this.ssh_ui
                        .picker_open
                        .then(|| super::ssh_location_view::render_location_panel(this, theme, cx)),
                ),
        )
        .children(dir.map(|dir| {
            div()
                .id("working-folder-open")
                .role(gpui::Role::Button)
                .cursor_pointer()
                .px_2()
                .py_1()
                .text_xs()
                .text_color(t.text_secondary)
                .child("Open")
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.open_working_folder(dir.clone(), cx);
                }))
        }));
    row
}

impl RootView {
    /// Ensures per-question custom input entities match the open question prompt.
    fn ensure_user_question_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted_id = self
            .state
            .pending_user_question
            .as_ref()
            .map(|card| card.prompt.id.clone());
        if self.user_question_inputs_for == wanted_id {
            return;
        }
        self.user_question_inputs.clear();
        self.user_question_inputs_for = wanted_id;
        if let Some(card) = &self.state.pending_user_question {
            for (at, item) in card.prompt.questions.iter().enumerate() {
                let placeholder = if item.options.is_empty() {
                    "Type your answer..."
                } else {
                    "Custom answer (optional)..."
                };
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                cx.subscribe(&input, move |this, entity, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = entity.read(cx).value().to_string();
                        this.dispatch(Message::SetUserQuestionCustom { question: at, text }, cx);
                    }
                })
                .detach();
                self.user_question_inputs.push(input);
            }
        }
    }

    /// Validates (or skips) the open question card and delivers answers to the store bridge.
    pub(crate) fn submit_user_question(&mut self, skip: bool, cx: &mut Context<Self>) {
        let Some(mut card) = self.state.pending_user_question.clone() else {
            return;
        };
        if !skip {
            for (i, input) in self.user_question_inputs.iter().enumerate() {
                if i < card.custom.len() {
                    card.custom[i] = input.read(cx).value().to_string();
                }
            }
        }
        let outcome = if skip {
            Ok(crate::user_questions::skipped_answers(&card))
        } else {
            crate::user_questions::build_submission(&card)
        };
        match outcome {
            Ok(answers) => {
                self.dispatch(Message::UserQuestionCleared, cx);
                let store = self.store.clone();
                cx.spawn(async move |_this, _cx| {
                    store.resolve_user_question(answers).await;
                })
                .detach();
            }
            Err(message) => self.dispatch(Message::UserQuestionValidationFailed(message), cx),
        }
        cx.notify();
    }

    /// Pushes initial search text into the popup search input, clears the
    /// composer's slash token and moves real GPUI focus into the popup.
    fn sync_palette_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(seed) = self.palette_seed.take() {
            self.composer
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.palette_search.update(cx, |input, cx| {
                input.set_value(seed.clone(), window, cx);
                input.set_cursor_position(
                    gpui_component::input::Position {
                        line: 0,
                        character: crate::commands::cursor_column_at_end(&seed),
                    },
                    window,
                    cx,
                );
            });
            let handle = self.palette_search.focus_handle(cx);
            handle.focus(window, cx);
        }
    }

    /// Visible palette rows `(command, description, icon)` filtered by popup search.
    pub(crate) fn palette_rows(&self, cx: &App) -> Vec<(String, String, &'static str)> {
        if !self.palette_open {
            return Vec::new();
        }
        let mut candidates: Vec<(String, String, &'static str)> = crate::commands::BUILTIN_COMMANDS
            .iter()
            .map(|(command, description)| {
                (
                    (*command).to_string(),
                    (*description).to_string(),
                    "\u{29c9}",
                )
            })
            .collect();
        candidates.extend(
            crate::skill_toggle::enabled_only(&self.state.skills)
                .into_iter()
                .map(|skill| {
                    (
                        format!("/{}", skill.name),
                        skill.description.clone(),
                        "\u{2b21}",
                    )
                }),
        );
        candidates.extend(self.plugin_commands.iter().map(|cmd| {
            let hint = cmd
                .argument_hint
                .as_deref()
                .map(|h| format!(" ({h})"))
                .unwrap_or_default();
            (
                format!("/{}", cmd.name),
                format!("[plugin: {}] {}{hint}", cmd.plugin_name, cmd.description),
                "\u{29c9}",
            )
        }));
        let mut seen_cmd = std::collections::BTreeSet::new();
        candidates.retain(|(command, _, _)| seen_cmd.insert(command.clone()));
        let pairs: Vec<(String, String)> = candidates
            .iter()
            .map(|(command, description, _)| (command.clone(), description.clone()))
            .collect();
        let query = self.palette_search.read(cx).value().to_string();
        crate::commands::filter_palette_entries(&query, &pairs)
            .into_iter()
            .filter_map(|index| candidates.get(index).cloned())
            .collect()
    }

    pub(crate) fn close_palette_popup(&mut self) {
        self.palette_open = false;
        self.palette_index = 0;
    }

    fn move_palette_selection(&mut self, key: crate::commands::PaletteKey, cx: &mut Context<Self>) {
        let rows = self.palette_rows(cx);
        let commands: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
        self.palette_index = crate::commands::clamp_palette_index(self.palette_index, rows.len());
        if let crate::commands::PaletteAction::Move(next) =
            crate::commands::palette_key_action(&commands, self.palette_index, key)
        {
            self.palette_index = next;
        }
        cx.notify();
    }

    fn handle_palette_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.palette_rows(cx);
        let commands: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
        let index = crate::commands::clamp_palette_index(self.palette_index, rows.len());
        let action =
            crate::commands::palette_key_action(&commands, index, crate::commands::PaletteKey::Tab);
        self.close_palette_popup();
        match action {
            crate::commands::PaletteAction::InsertText(text) => {
                self.insert_palette_command(text, window, cx);
            }
            _ => {
                let handle = self.composer.focus_handle(cx);
                handle.focus(window, cx);
                cx.notify();
            }
        }
    }

    fn handle_palette_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.palette_rows(cx);
        let commands: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
        let index = crate::commands::clamp_palette_index(self.palette_index, rows.len());
        let action = crate::commands::palette_key_action(
            &commands,
            index,
            crate::commands::PaletteKey::Enter,
        );
        if let crate::commands::PaletteAction::RunCommand(command) = action {
            self.composer
                .update(cx, |input, cx| input.set_value(command.clone(), window, cx));
            self.dispatch(Message::DraftChanged(command), cx);
            self.close_palette_popup();
            self.send_draft(window, cx);
        } else {
            self.close_palette_popup();
        }
        self.palette_search
            .update(cx, |input, cx| input.set_value("", window, cx));
        let handle = self.composer.focus_handle(cx);
        handle.focus(window, cx);
        cx.notify();
    }

    fn handle_palette_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette_popup();
        self.palette_search
            .update(cx, |input, cx| input.set_value("", window, cx));
        let handle = self.composer.focus_handle(cx);
        handle.focus(window, cx);
        cx.notify();
    }

    /// Inserts a palette command with trailing space, cursor at end and focus on composer.
    pub(crate) fn insert_palette_command(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_palette_popup();
        let col = crate::commands::cursor_column_at_end(&text);
        self.composer.update(cx, |input, cx| {
            input.set_value(text.clone(), window, cx);
            input.set_cursor_position(
                gpui_component::input::Position {
                    line: 0,
                    character: col,
                },
                window,
                cx,
            );
        });
        self.palette_search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.dispatch(Message::DraftChanged(text), cx);
        let handle = self.composer.focus_handle(cx);
        handle.focus(window, cx);
        cx.notify();
    }
}

/// Attachment line for a message bubble: image preview or file chip.
fn attachment_element(path: &str, theme: &crate::theme::Theme) -> gpui::AnyElement {
    let t = theme.colors;
    let file_name = std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let is_image = matches!(
        std::path::Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    );
    if is_image {
        gpui::img(path.to_string())
            .max_w(px(360.0))
            .rounded(px(theme.radius_card))
            .into_any_element()
    } else {
        h_flex()
            .items_center()
            .gap(px(theme.space_1))
            .rounded(px(theme.radius_interactive))
            .px_2p5()
            .py_1()
            .bg(t.surface_hover)
            .text_color(t.text_secondary)
            .text_xs()
            .child(format!("\u{2261} {file_name}"))
            .into_any_element()
    }
}

/// Engine that will run a downloaded file (by extension).
pub(crate) fn engine_for_file(file: &str) -> String {
    if file.ends_with(".gguf") {
        "llama.cpp".to_string()
    } else if file.ends_with(".safetensors") {
        "MLX".to_string()
    } else {
        "unknown".to_string()
    }
}

/// The dropdown menu of a composer selector, rendered above the tools row.
fn composer_menu(
    this: &RootView,
    menu: crate::app::ComposerMenu,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    match menu {
        ComposerMenu::Attach => attach_menu(theme, cx),
        ComposerMenu::Effort => effort_menu(this, theme, cx),
        ComposerMenu::Mode => mode_menu(this, theme, cx),
        // Strategy menu renders anchored above its chip inside folder_bar.
        ComposerMenu::Strategy => div().into_any_element(),
    }
}

/// The attach menu: files/photos, folder, slash commands.
fn attach_menu(theme: &crate::theme::Theme, cx: &mut Context<RootView>) -> gpui::AnyElement {
    let t = theme.colors;
    let card = v_flex()
        .id("attach-menu")
        .absolute()
        .bottom(px(84.0))
        .left(px(12.0))
        .min_w(px(240.0))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_1()
        .gap(px(2.0))
        .child(
            menu_row(theme, "attach-files", "\u{2261}", "Add files or photos").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    this.dispatch(Message::ToggleComposerMenu(ComposerMenu::Attach), cx);
                    this.pick_attachments(window, cx);
                    cx.stop_propagation();
                }),
            ),
        )
        .child(
            menu_row(theme, "attach-folder", "\u{25a4}", "Add folder").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    this.dispatch(Message::ToggleComposerMenu(ComposerMenu::Attach), cx);
                    this.pick_attachment_folder(window, cx);
                    cx.stop_propagation();
                }),
            ),
        )
        .child(
            menu_row(theme, "attach-slash", "/", "Slash commands").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    this.dispatch(Message::ToggleComposerMenu(ComposerMenu::Attach), cx);
                    this.composer.update(cx, |input, cx| {
                        input.set_value("/", window, cx);
                    });
                    cx.stop_propagation();
                }),
            ),
        );
    card.into_any_element()
}

/// One attach-menu row: flat icon lead + label.
fn menu_row(
    theme: &crate::theme::Theme,
    id: &'static str,
    icon: &'static str,
    label: &'static str,
) -> gpui::Stateful<gpui::Div> {
    let t = theme.colors;
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .px_2p5()
        .py_1p5()
        .items_center()
        .gap(px(theme.space_2))
        .text_sm()
        .text_color(t.text_primary)
        .child(
            div()
                .text_xl()
                .flex_none()
                .text_color(t.text_secondary)
                .child(icon),
        )
        .child(label)
}

/// The effort menu: model header, reasoning-effort items with a check mark,
/// collapsible token-limit section over the context presets.
fn effort_menu(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    const EFFORTS: [(&str, crate::app::ComposerEffort); 5] = [
        ("Off", crate::app::ComposerEffort::Off),
        ("Low", crate::app::ComposerEffort::Low),
        ("Medium", crate::app::ComposerEffort::Medium),
        ("High", crate::app::ComposerEffort::High),
        ("X-High", crate::app::ComposerEffort::XHigh),
    ];
    // Once the engine taught us its supported levels, offer exactly those
    // (plus Off, which never leaves the client).
    let efforts: Vec<(&str, crate::app::ComposerEffort)> =
        EFFORTS
            .into_iter()
            .filter(|(_, effort)| {
                effort.wire_value() == "off"
                    || this.state.supported_efforts.as_ref().is_none_or(|levels| {
                        levels.iter().any(|level| level == effort.wire_value())
                    })
            })
            .collect();
    const CONTEXT_PRESETS: [u32; 8] = [16, 32, 64, 128, 256, 384, 512, 1024];
    let model_label = this
        .state
        .engine_label
        .clone()
        .unwrap_or_else(|| "No model loaded".to_string());
    let mut card = v_flex()
        .id("effort-menu")
        .absolute()
        .bottom(px(84.0))
        .left(px(12.0))
        .w(px(280.0))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_1()
        .gap(px(2.0))
        .child(
            h_flex()
                .items_center()
                .gap(px(theme.space_2))
                .px_2p5()
                .py_2()
                .child(
                    div()
                        .text_xl()
                        .flex_none()
                        .text_color(t.text_secondary)
                        .child("\u{25a3}"),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child(model_label),
                ),
        )
        .child(
            div()
                .px_2p5()
                .py_1()
                .text_xs()
                .text_color(t.text_secondary)
                .child("REASONING EFFORT"),
        )
        .children(efforts.into_iter().map(|(label, effort)| {
            let selected = this.state.effort == effort;
            let check = selected.then(|| {
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(t.text_primary)
                    .child("\u{2713}")
            });
            h_flex()
                .id(gpui::SharedString::from(format!("effort-{label}")))
                .role(gpui::Role::Button)
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_2p5()
                .py_1p5()
                .items_center()
                .justify_between()
                .text_sm()
                .bg(if selected {
                    t.surface_hover
                } else {
                    gpui::transparent_black()
                })
                .text_color(t.text_primary)
                .child(label)
                .children(check)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        this.dispatch(Message::SetEffort(effort), cx);
                        cx.stop_propagation();
                    }),
                )
        }))
        .child(
            h_flex()
                .id("token-limit-toggle")
                .role(gpui::Role::Button)
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_2p5()
                .py_1p5()
                .items_center()
                .gap(px(theme.space_1))
                .text_xs()
                .text_color(t.text_secondary)
                .child(if this.token_limit_open {
                    "\u{25be}"
                } else {
                    "\u{25b8}"
                })
                .child("TOKEN LIMIT")
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _event, _window, cx| {
                        this.token_limit_open = !this.token_limit_open;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
        );
    if this.token_limit_open {
        card = card.child(
            h_flex()
                .flex_wrap()
                .gap(px(theme.space_1))
                .px_2p5()
                .pb_2()
                .children(CONTEXT_PRESETS.into_iter().map(|k| {
                    let selected = !this.state.context_custom_mode && this.context_k == k;
                    let label = if k >= 1024 {
                        "1M".to_string()
                    } else {
                        format!("{k}K")
                    };
                    div()
                        .id(gpui::SharedString::from(format!("menu-toklimit-{k}")))
                        .role(gpui::Role::Button)
                        .cursor_pointer()
                        .rounded(px(theme.radius_interactive))
                        .px_2()
                        .py_1()
                        .text_xs()
                        .bg(if selected { t.accent } else { t.surface_hover })
                        .text_color(if selected {
                            t.text_on_accent
                        } else {
                            t.text_secondary
                        })
                        .child(label)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _event, window, cx| {
                                this.context_k = k;
                                this.state.context_custom_mode = false;
                                this.context_custom
                                    .update(cx, |input, cx| input.set_value("", window, cx));
                                RootView::persist_launch_settings(this, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                })),
        );
    }
    card.into_any_element()
}

/// The mode menu: titled rows with an icon, a subtitle and a shortcut-style
/// number; Auto reads/edits/runs, Chat only talks, Ask first confirms,
/// Read only never writes.
fn mode_menu(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    const MODES: [(&str, &str, &str, crate::app::ComposerMode); 4] = [
        (
            "\u{270e}",
            "Chat only",
            "Just talk — cannot read your files or run commands",
            crate::app::ComposerMode::ChatOnly,
        ),
        (
            "?",
            "Ask first",
            "Asks your permission before running commands or editing files",
            crate::app::ComposerMode::AskFirst,
        ),
        (
            "\u{2315}",
            "Read only",
            "Reads files and plans steps without changing anything",
            crate::app::ComposerMode::ReadOnly,
        ),
        (
            "\u{3df}",
            "Auto",
            "Reads, edits files, and runs commands automatically",
            crate::app::ComposerMode::Auto,
        ),
    ];
    v_flex()
        .id("mode-menu")
        .absolute()
        .bottom(px(84.0))
        .left(px(12.0))
        .w(px(340.0))
        .rounded(px(theme.radius_card))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .p_1()
        .gap(px(2.0))
        .children(MODES.into_iter().map(|(icon, title, subtitle, mode)| {
            let selected = this.state.mode == mode;
            h_flex()
                .id(gpui::SharedString::from(format!("mode-{title}")))
                .role(gpui::Role::Button)
                .cursor_pointer()
                .rounded(px(theme.radius_interactive))
                .px_2p5()
                .py_2()
                .items_center()
                .gap(px(theme.space_2))
                .bg(if selected {
                    t.surface_hover
                } else {
                    gpui::transparent_black()
                })
                .child(
                    div()
                        .w(px(24.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xl()
                        .text_color(if selected { t.accent } else { t.text_secondary })
                        .child(icon),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_primary)
                                .child(title),
                        )
                        .child(div().text_xs().text_color(t.text_secondary).child(subtitle)),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .gap(px(theme.space_2))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_secondary)
                                .child(match mode {
                                    crate::app::ComposerMode::ChatOnly => "1",
                                    crate::app::ComposerMode::AskFirst => "2",
                                    crate::app::ComposerMode::ReadOnly => "3",
                                    crate::app::ComposerMode::Auto => "4",
                                }),
                        )
                        .children(
                            selected.then(|| {
                                div().text_sm().text_color(t.text_primary).child("\u{2713}")
                            }),
                        ),
                )
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        this.dispatch(Message::SetMode(mode), cx);
                        cx.stop_propagation();
                    }),
                )
        }))
        .into_any_element()
}

#[cfg(test)]
#[path = "root_chatfix_tests.rs"]
mod root_chatfix_tests;

#[cfg(test)]
#[path = "mcp_window_tests.rs"]
mod mcp_window_tests;

#[cfg(test)]
#[path = "pg3_plugins_window_tests.rs"]
mod pg3_plugins_window_tests;

#[cfg(test)]
#[path = "pg6_hooks_window_tests.rs"]
mod pg6_hooks_window_tests;

#[cfg(test)]
#[path = "mcp_restart_window_tests.rs"]
mod mcp_restart_window_tests;

#[cfg(test)]
#[path = "skill_toggle_window_tests.rs"]
mod skill_toggle_window_tests;

#[cfg(test)]
#[path = "skill_card_window_tests.rs"]
mod skill_card_window_tests;

#[cfg(test)]
#[path = "send_queue_window_tests.rs"]
mod send_queue_window_tests;

#[cfg(test)]
#[path = "send_queue_popover_window_tests.rs"]
mod send_queue_popover_window_tests;

#[cfg(test)]
#[path = "menu_density_window_tests.rs"]
mod menu_density_window_tests;

#[cfg(test)]
#[path = "worktree_strategy_window_tests.rs"]
mod worktree_strategy_window_tests;

#[cfg(test)]
#[path = "mcp_market_window_tests.rs"]
mod mcp_market_window_tests;

#[cfg(test)]
#[path = "mcp_kv_window_tests.rs"]
mod mcp_kv_window_tests;

#[cfg(test)]
#[path = "ssh_settings_window_tests.rs"]
mod ssh_settings_window_tests;

#[cfg(test)]
#[path = "ssh_location_window_tests.rs"]
mod ssh_location_window_tests;

#[cfg(test)]
#[path = "mcp_tool_panel_window_tests.rs"]
mod mcp_tool_panel_window_tests;

#[cfg(test)]
#[path = "models_dir_window_tests.rs"]
mod models_dir_window_tests;

#[cfg(test)]
#[path = "nested_scroll_tests.rs"]
mod nested_scroll_tests;

#[cfg(test)]
#[path = "user_question_view_tests.rs"]
mod user_question_view_tests;

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_palette_widgets(window, cx);
        self.sync_composer_placeholder(window, cx);
        self.ensure_user_question_inputs(window, cx);
        if self.settings_prompt_dirty {
            // The loaded system prompt reaches the editor here, where the
            // window is available (dispatch has none).
            self.settings_prompt_dirty = false;
            let prompt = self.state.app_settings.system_prompt.clone();
            self.settings_prompt_input
                .update(cx, |input, cx| input.set_value(prompt, window, cx));
        }
        super::settings_mcp_form::sync_mcp_inputs(self, window, cx);
        super::settings_mcp_market_inputs::sync_market_inputs(self, window, cx);
        super::cloud_providers_inputs::sync_cloud_inputs(self, window, cx);
        self.render_root(window, cx)
    }
}

fn composer_placeholder_text(model_loaded: bool) -> &'static str {
    if model_loaded {
        "Message the agent..."
    } else {
        "Load a model to start chatting\u{2026}"
    }
}

impl RootView {
    fn sync_composer_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let desired = composer_placeholder_text(self.state.engine_label.is_some());
        let current = self
            .composer
            .read(cx)
            .presentation()
            .placeholder()
            .to_string();
        if current != desired {
            self.composer
                .update(cx, |s, cx| s.set_placeholder(desired, window, cx));
        }
    }

    fn render_root(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme();
        let t = theme.colors;
        let current = self.state.current_chat().cloned();

        let sidebar = sidebar(self, &theme, cx);

        let engine_label = self
            .state
            .engine_label
            .clone()
            .unwrap_or_else(|| "No model loaded".to_string());
        let conversation_view = match current.clone() {
            Some(chat) => v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .p_6()
                .gap(px(theme.space_4))
                .child(
                    h_flex().items_center().justify_between().child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text_primary)
                            .child(chat.title().to_string()),
                    ),
                )
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .child(
                            v_flex()
                                .id("messages-scroll")
                                .debug_selector(|| "messages-scroll".to_string())
                                .on_scroll(cx.listener(
                                    |this, _event: &gpui::ScrollEvent, _window, _cx| {
                                        let gap = (this.messages_scroll.max_offset().y
                                            + this.messages_scroll.offset().y)
                                            .max(gpui::px(0.0));
                                        this.stick_to_bottom = crate::app::next_stick_to_bottom(
                                            this.stick_to_bottom,
                                            f64::from(f32::from(gap)),
                                        );
                                    },
                                ))
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .gap(px(theme.space_3))
                                .overflow_y_scroll()
                                .track_scroll(&self.messages_scroll)
                                .children({
                                    let messages = chat.messages();
                                    let positions: std::collections::HashMap<
                                        tessari_chat_types::MessageId,
                                        usize,
                                    > = messages
                                        .iter()
                                        .enumerate()
                                        .map(|(i, m)| (m.id(), i))
                                        .collect();
                                    crate::tool_blocks::build_turn_blocks(messages)
                                        .into_iter()
                                        .map(|block| {
                                            super::tool_blocks_view::render_turn_block(
                                                self, &block, &positions, &chat, &theme, cx,
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .children(self.state.pending_user.as_ref().map(|content| {
                                    div()
                                        .rounded(px(theme.radius_card))
                                        .px_4()
                                        .py_3()
                                        .w_full()
                                        .bg(t.accent)
                                        .text_color(t.text_on_accent)
                                        .text_size(px(self.state.app_settings.chat_font_size.px()))
                                        .child(content.clone())
                                        .children(
                                            self.state
                                                .pending_attachments
                                                .iter()
                                                .map(|path| attachment_element(path, &theme)),
                                        )
                                        .into_any_element()
                                }))
                                .children(self.state.streaming.as_ref().map(|reply| {
                                    let live_positions: std::collections::HashMap<
                                        tessari_chat_types::MessageId,
                                        usize,
                                    > = chat
                                        .messages()
                                        .iter()
                                        .enumerate()
                                        .map(|(i, m)| (m.id(), i))
                                        .collect();
                                    let mut live_col =
                                        v_flex().w_full().gap(px(theme.space_2)).children(
                                            crate::tool_blocks::live::build_live_turn_blocks(reply)
                                                .into_iter()
                                                .map(|block| {
                                                    super::tool_blocks_view::render_turn_block(
                                                        self,
                                                        &block,
                                                        &live_positions,
                                                        &chat,
                                                        &theme,
                                                        cx,
                                                    )
                                                })
                                                .collect::<Vec<_>>(),
                                        );
                                    if !reply.tasks.is_empty() {
                                        let done =
                                            reply.tasks.iter().filter(|task| task.done).count();
                                        live_col = live_col.child(
                                            div()
                                                .w_full()
                                                .text_xs()
                                                .text_color(t.text_secondary)
                                                .child(format!(
                                                    "Tasks · {}/{} done",
                                                    done,
                                                    reply.tasks.len()
                                                )),
                                        );
                                    }
                                    live_col.into_any_element()
                                })),
                        )
                        .children(
                            (self.state.composer_menu != Some(crate::app::ComposerMenu::Strategy)
                                && !self.ssh_ui.picker_open)
                                .then(|| scroll_to_bottom_button(&theme, cx)),
                        ),
                )
                .children(self.state.pending_approvals.iter().map(|request| {
                    let args_preview: String = request.arguments.chars().take(120).collect();
                    v_flex()
                        .id(gpui::SharedString::from(format!("ap-{}", request.id)))
                        .rounded(px(theme.radius_card))
                        .border_1()
                        .border_color(t.warning)
                        .px_3()
                        .py_2()
                        .gap(px(theme.space_2))
                        .max_w(px(640.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_flex()
                                        .gap(px(theme.space_2))
                                        .items_center()
                                        .child(div().text_color(t.warning).child("\u{26a0}"))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(t.text_primary)
                                                .child(format!("Allow {}?", request.name)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.text_secondary)
                                        .child(args_preview),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(theme.space_2))
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "ap-yes-{}",
                                            request.id
                                        )))
                                        .role(gpui::Role::Button)
                                        .cursor_pointer()
                                        .rounded(px(theme.radius_interactive))
                                        .px_3()
                                        .py_1()
                                        .bg(t.accent)
                                        .text_color(t.text_on_accent)
                                        .text_xs()
                                        .child("Allow")
                                        .on_click(cx.listener({
                                            let id = request.id.clone();
                                            move |this, _event, _window, cx| {
                                                this.resolve_approval(id.clone(), true, false, cx);
                                            }
                                        })),
                                )
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "ap-always-{}",
                                            request.id
                                        )))
                                        .role(gpui::Role::Button)
                                        .cursor_pointer()
                                        .rounded(px(theme.radius_interactive))
                                        .px_3()
                                        .py_1()
                                        .bg(t.surface_raised)
                                        .text_color(t.text_primary)
                                        .text_xs()
                                        .child("Always in chat")
                                        .on_click(cx.listener({
                                            let id = request.id.clone();
                                            move |this, _event, _window, cx| {
                                                this.resolve_approval(id.clone(), true, true, cx);
                                            }
                                        })),
                                )
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "ap-no-{}",
                                            request.id
                                        )))
                                        .role(gpui::Role::Button)
                                        .cursor_pointer()
                                        .rounded(px(theme.radius_interactive))
                                        .px_3()
                                        .py_1()
                                        .bg(t.surface_raised)
                                        .text_color(t.text_secondary)
                                        .text_xs()
                                        .child("Deny")
                                        .on_click(cx.listener({
                                            let id = request.id.clone();
                                            move |this, _event, _window, cx| {
                                                this.resolve_approval(id.clone(), false, false, cx);
                                            }
                                        })),
                                ),
                        )
                        .into_any_element()
                }))
                .children(
                    (self.state.streaming.is_none())
                        .then(|| {
                            self.state.last_reply_stats.map(
                                |(tokens, tok_per_s, elapsed, reasoning)| {
                                    let reasoning_block = if reasoning > 0 {
                                        format!(" \u{b7} {} reasoning", format_count(reasoning))
                                    } else {
                                        String::new()
                                    };
                                    h_flex()
                                        .gap(px(theme.space_2))
                                        .items_center()
                                        .text_xs()
                                        .text_color(t.text_secondary)
                                        .child(format!(
                                            "{} \u{b7} {:.1} tok/s \u{b7} {}{} \u{b7} {} this chat",
                                            format_count(tokens),
                                            tok_per_s,
                                            format_elapsed(elapsed),
                                            reasoning_block,
                                            format_count(
                                                self.state
                                                    .session_tokens
                                                    .0
                                                    .saturating_add(self.state.session_tokens.1),
                                            ),
                                        ))
                                        .into_any_element()
                                },
                            )
                        })
                        .into_iter()
                        .flatten(),
                )
                .children(self.live_turn_status_bar(&theme))
                .child(self.context_notice_bar(&theme, cx))
                .children(super::user_question_card::render_user_question_card(
                    self, &theme, cx,
                ))
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(theme.space_1))
                        .children(super::send_queue_popover::render_send_queue_area(
                            self, &theme, cx,
                        ))
                        .child(composer_bar(self, &theme, cx)),
                )
                .into_any_element(),
            None => v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .p_6()
                .gap(px(theme.space_4))
                .child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(theme.space_6))
                        .child(
                            div()
                                .text_2xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_primary)
                                .child("What do we start with?"),
                        ),
                )
                // The same composer as in a chat: effort/mode chips,
                // attachments and send — the first window is a ready chat
                // window, not a bare stub (user directive).
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(theme.space_1))
                        .children(super::send_queue_popover::render_send_queue_area(
                            self, &theme, cx,
                        ))
                        .child(composer_bar(self, &theme, cx)),
                )
                .into_any_element(),
        };
        let conversation: gpui::AnyElement = match self.state.nav {
            crate::app::NavSection::Library => library_panel(self, &theme, cx).into_any_element(),
            crate::app::NavSection::ActiveModel => {
                active_model_panel(self, &theme, cx).into_any_element()
            }
            crate::app::NavSection::Monitor => monitor_panel(self, &theme, cx).into_any_element(),
            crate::app::NavSection::ModelSearch => {
                super::search::search_panel(self, &theme, cx).into_any_element()
            }
            crate::app::NavSection::Engines => engines_panel(self, &theme, cx).into_any_element(),
            crate::app::NavSection::Skills => {
                super::skills_view::skills_panel(self, &theme, cx).into_any_element()
            }
            crate::app::NavSection::Chats => conversation_view,
            crate::app::NavSection::Settings => {
                super::settings::settings_panel(self, _window, &theme, cx).into_any_element()
            }
            crate::app::NavSection::Server => {
                super::server_view::server_panel(self, &theme, _window, cx).into_any_element()
            }
            crate::app::NavSection::CloudProviders => {
                super::cloud_providers_view::cloud_manage_panel(self, &theme, cx)
            }
        };

        let error_banner = self.state.last_error.as_ref().map(|error| {
            // A raw engine error can be one huge JSON line. The banner wraps
            // at the container width (never stretches the window) and the
            // full text unfolds downward in a bounded, scrollable box.
            let expanded = self.state.error_expanded;
            let preview: String = error
                .chars()
                .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(180)
                .collect();
            let preview = if error.chars().count() > 180 || error.contains('\n') {
                format!("{preview}…")
            } else {
                preview
            };
            let mut banner = v_flex()
                .w_full()
                .max_w_full()
                .min_w(px(0.0))
                .rounded(px(theme.radius_interactive))
                .bg(t.error.opacity(0.15))
                .px_3()
                .py_2()
                .gap(px(2.0))
                .child(
                    h_flex()
                        .w_full()
                        .min_w(px(0.0))
                        .items_center()
                        .gap(px(theme.space_2))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_normal()
                                .text_sm()
                                .text_color(t.error)
                                .child(if expanded { String::new() } else { preview }),
                        )
                        .child(
                            Button::new("toggle-error")
                                .ghost()
                                .label(if expanded { "▸ Hide" } else { "▾ Details" })
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.dispatch(Message::ToggleErrorExpanded, cx);
                                })),
                        )
                        .child(
                            Button::new("dismiss-error")
                                .ghost()
                                .label("Dismiss")
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.dispatch(Message::DismissError, cx);
                                })),
                        ),
                );
            if expanded {
                banner = banner.child(
                    div()
                        .id("error-full-text")
                        .w_full()
                        .min_w(px(0.0))
                        .max_h(px(240.0))
                        .track_scroll(&self.error_full_text_scroll)
                        .on_scroll(
                            |_: &gpui::ScrollEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                                cx.stop_propagation();
                            },
                        )
                        .overflow_y_scroll()
                        .text_xs()
                        .text_color(t.error)
                        .whitespace_normal()
                        .child(error.clone()),
                );
            }
            banner
        });

        let confirm_dialog = self.state.confirm_delete.clone().map(|subject| {
            let (what, detail) = match subject {
                crate::app::DeleteSubject::Chat(id) => {
                    let title = self
                        .state
                        .chats
                        .iter()
                        .find(|chat| chat.id() == id)
                        .map(|chat| chat.title().to_string())
                        .unwrap_or_else(|| "this chat".to_string());
                    (
                        format!("Delete “{title}”?"),
                        "All of its messages will be removed.".to_string(),
                    )
                }
                crate::app::DeleteSubject::Project(id) => {
                    let name = self
                        .state
                        .projects
                        .iter()
                        .find(|project| project.id() == id)
                        .map(|project| project.name().to_string())
                        .unwrap_or_else(|| "this project".to_string());
                    (
                        format!("Delete project “{name}”?"),
                        "Its chats will be moved out of the group.".to_string(),
                    )
                }
                crate::app::DeleteSubject::Model(path) => {
                    let name = self
                        .state
                        .models
                        .iter()
                        .find(|model| model.path == path)
                        .map(|model| model.name.clone())
                        .unwrap_or_else(|| "this model".to_string());
                    (
                        format!("Delete model “{name}”?"),
                        "The model file will be removed from disk.".to_string(),
                    )
                }
            };
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.surface_base.opacity(0.6))
                .child(
                    v_flex()
                        .w(px(360.0))
                        .rounded(px(theme.radius_card))
                        .border_1()
                        .border_color(t.border)
                        .bg(t.surface_raised)
                        .p_4()
                        .gap(px(theme.space_3))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_primary)
                                .child(what),
                        )
                        .child(div().text_sm().text_color(t.text_secondary).child(detail))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(theme.space_2))
                                .child(
                                    Button::new("cancel-delete")
                                        .ghost()
                                        .label("Cancel")
                                        .on_click(cx.listener(|this, _event, _window, cx| {
                                            this.dispatch(Message::CancelDelete, cx);
                                        })),
                                )
                                .child(
                                    Button::new("confirm-delete")
                                        .primary()
                                        .label("Delete")
                                        .on_click(cx.listener(|this, _event, _window, cx| {
                                            this.confirm_delete(cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element()
        });

        let copy_toast = self.state.copy_toast_visible.then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("copy-toast")
                        .role(gpui::Role::Status)
                        .aria_label("Message copied")
                        .rounded(px(theme.radius_card))
                        .border_1()
                        .border_color(t.accent)
                        .bg(t.surface_raised)
                        .px_4()
                        .py_2p5()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_primary)
                        .child("Copied"),
                )
        });

        let downloads_window_el = self
            .state
            .show_downloads
            .then(|| downloads_window(self, &theme, cx));

        // First visit to Model Search preloads the popular list (empty query
        // sorts by downloads on the API side).
        if self.state.nav == crate::app::NavSection::ModelSearch
            && self.state.catalog_tab == crate::model_tabs::ModelTab::All
            && !self.state.catalog_searched
            && !self.state.catalog_searching
        {
            self.run_catalog_search(cx);
        }

        // Follow bottom on every render while pinned (tokens, thinking, tool
        // groups and diffs all change height dynamically); user scroll away
        // from bottom sets `stick_to_bottom = false` via on_scroll above.
        let message_count = current
            .as_ref()
            .map(|chat| chat.messages().len())
            .unwrap_or(0);
        if self.stick_to_bottom {
            self.messages_scroll.scroll_to_bottom();
        }
        if message_count != self.seen_message_count {
            self.seen_message_count = message_count;
        }

        // Transparent layer under the open composer menu: pressing anywhere
        // outside the menu dismisses it (the menu itself paints above) and
        // the press does not reach the controls underneath.
        let menu_dismiss = self.state.composer_menu.map(|menu| {
            div()
                .id("composer-menu-dismiss")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        if this.state.composer_menu == Some(menu) {
                            this.dispatch(Message::ToggleComposerMenu(menu), cx);
                        }
                        cx.stop_propagation();
                    }),
                )
        });

        div()
            .size_full()
            .bg(t.surface_base)
            .text_color(t.text_primary)
            .child(
                h_flex()
                    .size_full()
                    .child(sidebar)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .relative()
                            .children(menu_dismiss)
                            .child(
                                h_flex()
                                    .w_full()
                                    .p_3()
                                    .items_center()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(t.border)
                                    .child(match &current {
                                        Some(chat) => div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.text_primary)
                                            .child(chat.title().to_string()),
                                        None => div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.text_primary)
                                            .child("New conversation"),
                                    })
                                    .child(
                                        h_flex()
                                            .gap(px(theme.space_2))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(t.text_secondary)
                                                    .child(engine_label.clone()),
                                            )
                                            .child(top_bar_stats(&self.state, &theme))
                                            .children(download_badge(&self.state, &theme, cx)),
                                    ),
                            )
                            .children(error_banner)
                            .child(self.mcp_status_notice_bar(&theme, cx))
                            .child(super::skills_view::skill_status_notice_bar(
                                self, &theme, cx,
                            ))
                            .child(conversation),
                    )
                    .children(confirm_dialog)
                    .children(downloads_window_el)
                    .children(copy_toast),
            )
    }
}

fn scroll_to_bottom_button(
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> gpui::AnyElement {
    let t = theme.colors;
    div()
        .id("scroll-to-bottom-btn")
        .debug_selector(|| "scroll-to-bottom-btn".to_string())
        .role(gpui::Role::Button)
        .aria_label("Scroll to bottom")
        .cursor_pointer()
        .absolute()
        .bottom(px(14.0))
        .right(px(16.0))
        .w(px(34.0))
        .h(px(34.0))
        .rounded(px(17.0))
        .border_1()
        .border_color(t.border)
        .bg(t.surface_raised)
        .flex()
        .items_center()
        .justify_center()
        .text_base()
        .text_color(t.text_primary)
        .child("\u{2193}")
        .on_click(cx.listener(|this, _event, _window, cx| {
            this.jump_to_bottom(cx);
        }))
        .into_any_element()
}

/// Top-bar download icon; visible while downloads are running or queued.
fn download_badge(
    state: &AppState,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> Option<gpui::AnyElement> {
    let t = theme.colors;
    let active = state
        .downloads
        .iter()
        .filter(|download| !download.done)
        .count();
    if active == 0 {
        return None;
    }
    let el = div()
        .id("downloads-toggle")
        .debug_selector(|| "downloads-toggle".to_string())
        .role(gpui::Role::Button)
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .px_2()
        .py_1()
        .text_xs()
        .text_color(if active > 0 {
            t.accent
        } else {
            t.text_secondary
        })
        .child(format!("↓ {active}"))
        .on_click(cx.listener(|this, _event, _window, cx| {
            this.dispatch(Message::ToggleDownloadsWindow, cx);
        }))
        .into_any_element();
    Some(el)
}

/// The downloads queue window: file, progress bar, percent, size, speed.
fn downloads_window(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let now = now_millis();
    let rows = this.state.downloads.iter().map(|download| {
        let ratio = download.ratio().unwrap_or(0.0);
        let percent = format!("{:.0}%", ratio * 100.0);
        let size = match download.total {
            Some(total) => format!(
                "{:.2} / {:.2} GB",
                download.downloaded as f64 / 1_073_741_824.0,
                total as f64 / 1_073_741_824.0
            ),
            None => format!("{:.2} GB", download.downloaded as f64 / 1_073_741_824.0),
        };
        let speed = format!("{:.1} MB/s", download.bytes_per_second(now) / 1_048_576.0);
        h_flex()
            .w_full()
            .items_center()
            .gap(px(theme.space_3))
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .text_color(t.text_primary)
                    .child(format!("{} · {}", download.file_name, download.engine)),
            )
            .child(
                h_flex()
                    .w(px(160.0))
                    .h(px(6.0))
                    .rounded(px(3.0))
                    .bg(t.surface_hover)
                    .child(
                        div()
                            .w(px(160.0 * ratio as f32))
                            .h(px(6.0))
                            .rounded(px(3.0))
                            .bg(t.accent),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.text_secondary)
                    .child(if download.done {
                        "Downloaded".to_string()
                    } else {
                        format!("{percent} · {size} · {speed}")
                    }),
            )
            .child(if download.done {
                div().into_any_element()
            } else {
                let key = download.key.clone();
                Button::new(format!("cancel-{}", download.key))
                    .ghost()
                    .label("Cancel")
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.cancel_download(&key, cx);
                    }))
                    .into_any_element()
            })
    });
    let empty = this.state.downloads.is_empty();
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.surface_base.opacity(0.6))
        .child(
            v_flex()
                .w(px(560.0))
                .max_h(px(420.0))
                .rounded(px(theme.radius_card))
                .border_1()
                .border_color(t.border)
                .bg(t.surface_raised)
                .p_4()
                .gap(px(theme.space_3))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_primary)
                                .child("Downloads"),
                        )
                        .child(
                            Button::new("close-downloads")
                                .ghost()
                                .label("Close")
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.dispatch(Message::ToggleDownloadsWindow, cx);
                                })),
                        ),
                )
                .child(if empty {
                    div()
                        .text_sm()
                        .text_color(t.text_secondary)
                        .child("No downloads yet.")
                        .into_any_element()
                } else {
                    v_flex()
                        .gap(px(theme.space_3))
                        .children(rows)
                        .into_any_element()
                }),
        )
}

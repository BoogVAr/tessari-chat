//! Storage aggregate: the only public entry point of the crate.

use std::path::Path;
use std::sync::Arc;

use tessari_chat_constants::{
    CHATS_KEYSPACE, CLOUD_PROVIDERS_KEYSPACE, ENGINES_KEYSPACE, MCP_SERVERS_KEYSPACE,
    MESSAGES_KEYSPACE, MODEL_SETTINGS_KEYSPACE, PLUGINS_KEYSPACE, PROJECTS_KEYSPACE,
    SETTINGS_KEYSPACE, SKILLS_KEYSPACE, SSH_HOSTS_KEYSPACE,
};
use tessarikv::{Db, DbOptions};

use crate::chats::{keyspace_options, ChatRepository, ChatService, TessariKvChatRepository};
use crate::cloud_providers::{
    keyspace_options as cloud_providers_keyspace_options, CloudProvidersRepository,
    CloudProvidersService, TessariKvCloudProvidersRepository,
};
use crate::engines::{
    keyspace_options as engines_keyspace_options, EngineRepository, EnginesService,
    TessariKvEngineRepository,
};
use crate::mcp_servers::{
    keyspace_options as mcp_servers_keyspace_options, McpServersRepository, McpServersService,
    TessariKvMcpServersRepository,
};
use crate::model_settings::{
    keyspace_options as model_settings_keyspace_options, ModelSettingsRepository,
    ModelSettingsService, TessariKvModelSettingsRepository,
};
use crate::plugins::{
    keyspace_options as plugins_keyspace_options, PluginsRepository, PluginsService,
    TessariKvPluginsRepository,
};
use crate::settings::{SettingsRepository, SettingsService, TessariKvSettingsRepository};
use crate::skills::{
    keyspace_options as skills_keyspace_options, SkillRepository, SkillsService,
    TessariKvSkillRepository,
};
use crate::ssh_hosts::{
    keyspace_options as ssh_hosts_keyspace_options, SshHostService, SshHostsRepository,
    TessariKvSshHostsRepository,
};
use crate::Result;

/// Aggregate exposing only domain services.
#[derive(Clone)]
pub struct Storage {
    chats: ChatService,
    settings: SettingsService,
    skills: SkillsService,
    engines: EnginesService,
    model_settings: ModelSettingsService,
    mcp_servers: McpServersService,
    cloud_providers: CloudProvidersService,
    ssh_hosts: SshHostService,
    plugins: PluginsService,
}

impl Storage {
    /// Opens an in-memory store (nothing survives the process; tests, ephemeral mode).
    pub async fn in_memory() -> Result<Self> {
        let options = Self::options()?
            .to_builder()
            .storage(tessarikv::StorageMode::Memory)
            .build()
            .map_err(|error| crate::Error::Engine(error.to_string()))?;
        let db = Db::open(":memory:", options).await?;
        Self::from_db(db).await
    }

    /// Opens a durable store rooted at `path` (the `db` directory of the data root).
    pub async fn open_tessarikv(path: impl AsRef<Path>) -> Result<Self> {
        let options = Self::options()?;
        let db = Db::open(path, options).await?;
        Self::from_db(db).await
    }

    /// Every keyspace is named at every open (the engine refuses unnamed ones).
    fn options() -> Result<DbOptions> {
        DbOptions::builder()
            .create_if_missing(true)
            .create_missing_keyspaces(true)
            .keyspace(CHATS_KEYSPACE, keyspace_options())
            .keyspace(MESSAGES_KEYSPACE, keyspace_options())
            .keyspace(PROJECTS_KEYSPACE, keyspace_options())
            .keyspace(SETTINGS_KEYSPACE, keyspace_options())
            .keyspace(SKILLS_KEYSPACE, skills_keyspace_options())
            .keyspace(ENGINES_KEYSPACE, engines_keyspace_options())
            .keyspace(MODEL_SETTINGS_KEYSPACE, model_settings_keyspace_options())
            .keyspace(MCP_SERVERS_KEYSPACE, mcp_servers_keyspace_options())
            .keyspace(CLOUD_PROVIDERS_KEYSPACE, cloud_providers_keyspace_options())
            .keyspace(SSH_HOSTS_KEYSPACE, ssh_hosts_keyspace_options())
            .keyspace(PLUGINS_KEYSPACE, plugins_keyspace_options())
            .build()
            .map_err(|error| crate::Error::Engine(error.to_string()))
    }

    async fn from_db(db: Db) -> Result<Self> {
        let db = Arc::new(db);
        let chats: Arc<dyn ChatRepository> =
            Arc::new(TessariKvChatRepository::new(db.clone()).await?);
        let settings: Arc<dyn SettingsRepository> =
            Arc::new(TessariKvSettingsRepository::new(db.clone()).await?);
        let skills: Arc<dyn SkillRepository> =
            Arc::new(TessariKvSkillRepository::new(db.clone()).await?);
        let engines: Arc<dyn EngineRepository> =
            Arc::new(TessariKvEngineRepository::new(db.clone()).await?);
        let model_settings: Arc<dyn ModelSettingsRepository> =
            Arc::new(TessariKvModelSettingsRepository::new(db.clone()).await?);
        let cloud_providers: Arc<dyn CloudProvidersRepository> =
            Arc::new(TessariKvCloudProvidersRepository::new(db.clone()).await?);
        let mcp_servers: Arc<dyn McpServersRepository> =
            Arc::new(TessariKvMcpServersRepository::new(db.clone()).await?);
        let ssh_hosts: Arc<dyn SshHostsRepository> =
            Arc::new(TessariKvSshHostsRepository::new(db.clone()).await?);
        let plugins: Arc<dyn PluginsRepository> =
            Arc::new(TessariKvPluginsRepository::new(db).await?);
        Ok(Self {
            chats: ChatService::new(chats),
            settings: SettingsService::new(settings),
            skills: SkillsService::new(skills),
            engines: EnginesService::new(engines),
            model_settings: ModelSettingsService::new(model_settings),
            mcp_servers: McpServersService::new(mcp_servers),
            cloud_providers: CloudProvidersService::new(cloud_providers),
            ssh_hosts: SshHostService::new(ssh_hosts),
            plugins: PluginsService::new(plugins),
        })
    }

    /// Chat domain service.
    pub fn chats(&self) -> ChatService {
        self.chats.clone()
    }

    /// Settings domain service (all application settings live in the database).
    pub fn settings(&self) -> SettingsService {
        self.settings.clone()
    }

    /// Skills registry service.
    pub fn skills(&self) -> SkillsService {
        self.skills.clone()
    }

    /// Installed engines registry service.
    pub fn engines(&self) -> EnginesService {
        self.engines.clone()
    }

    /// Per-model launch-settings service.
    pub fn model_settings(&self) -> ModelSettingsService {
        self.model_settings.clone()
    }

    /// MCP servers domain service (CRUD over TessariKV).
    pub fn mcp_servers(&self) -> McpServersService {
        self.mcp_servers.clone()
    }

    /// Cloud providers domain service (CRUD and masked views over TessariKV).
    pub fn cloud_providers(&self) -> CloudProvidersService {
        self.cloud_providers.clone()
    }

    /// SSH hosts registry domain service.
    pub fn ssh_hosts(&self) -> SshHostService {
        self.ssh_hosts.clone()
    }

    /// Plugins registry domain service.
    pub fn plugins(&self) -> PluginsService {
        self.plugins.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn in_memory_storage_opens() {
        let storage = Storage::in_memory().await.unwrap();
        let chat = storage.chats().create_chat(None, None).await.unwrap();
        assert!(!chat.title().is_empty());
    }
}

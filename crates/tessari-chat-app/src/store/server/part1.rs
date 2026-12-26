//! Store server units (pure code-motion split from store.rs).

use super::*;

impl StorageStore {
    /// Starts the local model server at launch when `server_settings.auto_start` is set.
    pub async fn autostart_server(&self) -> std::result::Result<(), String> {
        let settings_service = self.services.settings.clone();
        let mgr = self.server_manager.clone();
        bridge(async move {
            let cfg = crate::server_bridge::load_settings(&settings_service).await;
            if cfg.auto_start {
                mgr.start(cfg).await.map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn server_snapshot_impl(
        &self,
    ) -> std::result::Result<tessari_chat_ui::ServerSnapshot, String> {
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        let active = self.active.clone();
        bridge(async move {
            let cfg = crate::server_bridge::load_settings(&settings_service).await;
            let context_window = {
                let slot = active.read().await;
                slot.engine.as_ref().and_then(|e| e.context_window())
            };
            Ok(crate::server_bridge::build_snapshot(&mgr, &cfg, context_window).await)
        })
        .await
    }

    pub(crate) async fn server_start_impl(
        &self,
        settings: tessari_chat_ui::ServerSettingsData,
    ) -> std::result::Result<tessari_chat_ui::ServerStatusData, String> {
        let cfg = crate::server_bridge::to_infra_settings(settings);
        cfg.validate().map_err(|e| e.to_string())?;
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        bridge(async move {
            settings_service
                .set("server_settings", &cfg)
                .await
                .map_err(|e| e.to_string())?;
            mgr.start(cfg)
                .await
                .map(crate::server_bridge::to_ui_status)
                .map_err(|e| e.to_string())
        })
        .await
    }

    pub(crate) async fn server_stop_impl(
        &self,
    ) -> std::result::Result<tessari_chat_ui::ServerStatusData, String> {
        let mgr = self.server_manager.clone();
        bridge(async move {
            mgr.stop().await.map_err(|e| e.to_string())?;
            Ok(crate::server_bridge::to_ui_status(mgr.status().await))
        })
        .await
    }

    pub(crate) async fn server_save_settings_impl(
        &self,
        settings: tessari_chat_ui::ServerSettingsData,
    ) -> std::result::Result<(), String> {
        let cfg = crate::server_bridge::to_infra_settings(settings);
        cfg.validate().map_err(|e| e.to_string())?;
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        bridge(async move {
            settings_service
                .set("server_settings", &cfg)
                .await
                .map_err(|e| e.to_string())?;
            if mgr.status().await.running {
                mgr.start(cfg).await.map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn server_clear_activity_impl(&self) -> std::result::Result<(), String> {
        self.server_manager.telemetry().clear();
        Ok(())
    }

    pub(crate) async fn server_integrations_impl(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_ui::IntegrationToolDto>, String> {
        let (claude_dir, codex_dir) = crate::server_bridge::runtime_client_dirs();
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        bridge(async move {
            crate::server_bridge::integrations_with_dirs(
                &mgr,
                &settings_service,
                claude_dir,
                codex_dir,
            )
            .await
        })
        .await
    }

    pub(crate) async fn server_connect_tool_impl(
        &self,
        tool_id: String,
        allow_foreign_override: bool,
    ) -> std::result::Result<tessari_chat_ui::ToolConnectOutcome, String> {
        let (claude_dir, codex_dir) = crate::server_bridge::runtime_client_dirs();
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        let active = self.active.clone();
        bridge(async move {
            crate::server_bridge::connect_tool_with_dirs(
                &mgr,
                &settings_service,
                &active,
                claude_dir,
                codex_dir,
                &tool_id,
                allow_foreign_override,
            )
            .await
        })
        .await
    }

    pub(crate) async fn server_disconnect_tool_impl(
        &self,
        tool_id: String,
    ) -> std::result::Result<(), String> {
        let (claude_dir, codex_dir) = crate::server_bridge::runtime_client_dirs();
        bridge(async move {
            crate::server_bridge::disconnect_tool_with_dirs(claude_dir, codex_dir, &tool_id).await
        })
        .await
    }
}

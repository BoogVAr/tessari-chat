//! Store mcp units (pure code-motion split from store.rs).

use super::*;

pub(crate) fn open_mcp_oauth_browser(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = url;
        tracing::warn!("MCP OAuth browser opening is supported on macOS only in this build");
    }
}

impl StorageStore {
    /// Graceful shutdown: unloads the active engine so its server process
    /// (llama.cpp / MLX sidecar child) is terminated before the app exits.
    pub fn mcp_manager(&self) -> Arc<crate::mcp_manager::McpManager> {
        self.mcp_manager.clone()
    }

    pub fn with_mcp_manager(mut self, manager: crate::mcp_manager::McpManager) -> Self {
        self.mcp_manager = Arc::new(manager);
        self
    }

    pub fn with_mcp_oauth_opener<F>(mut self, opener: F) -> Self
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.mcp_oauth_opener = Arc::new(opener);
        self
    }

    pub(crate) async fn mcp_list_impl(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move { crate::mcp_bridge::load_ui_rows(&svc, &mgr).await }).await
    }

    pub(crate) async fn connect_enabled_mcp_impl(&self) -> std::result::Result<(), String> {
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            mgr.connect_enabled().await.map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub(crate) async fn mcp_save_impl(
        &self,
        form: tessari_chat_ui::McpFormDraft,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            let existing = match &form.editing_id {
                Some(id) => Some(
                    svc.get_record(id)
                        .await
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "mcp_servers.id: MCP server no longer exists".to_string())?,
                ),
                None => None,
            };
            let draft = crate::mcp_bridge::form_to_server_draft(&form, existing.as_ref())?;
            let enable_after = draft.enabled;
            let target_id = match &form.editing_id {
                Some(id) => {
                    svc.update(id, draft).await.map_err(|e| e.to_string())?;
                    id.clone()
                }
                None => svc.create(draft).await.map_err(|e| e.to_string())?.id,
            };
            if enable_after {
                mgr.healthcheck(&target_id)
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                let _ = mgr.close_server_session(&target_id).await;
            }
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }

    pub(crate) async fn mcp_delete_impl(
        &self,
        server_id: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            mgr.remove_server(&server_id)
                .await
                .map_err(|e| e.to_string())?;
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }

    pub(crate) async fn mcp_import_json_impl(
        &self,
        text: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move { crate::mcp_bridge::import_mcp_batch(&svc, &mgr, &text).await }).await
    }

    pub(crate) async fn mcp_set_enabled_impl(
        &self,
        server_id: String,
        enabled: bool,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            mgr.set_enabled(&server_id, enabled)
                .await
                .map_err(|e| e.to_string())?;
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }

    pub(crate) async fn mcp_cached_tool_names_impl(
        &self,
        server_id: String,
    ) -> std::result::Result<Vec<String>, String> {
        let mgr = self.mcp_manager.clone();
        bridge(async move { Ok(mgr.cached_tool_names_for_server(&server_id)) }).await
    }

    pub(crate) async fn mcp_disabled_tools_map_impl(
        &self,
    ) -> std::result::Result<
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
        String,
    > {
        let settings_svc = self.services.settings.clone();
        bridge(async move {
            Ok(crate::mcp_tool_prefs::load_tool_prefs(&settings_svc)
                .await
                .disabled)
        })
        .await
    }

    pub(crate) async fn mcp_set_tool_enabled_impl(
        &self,
        server_id: String,
        tool_name: String,
        enabled: bool,
    ) -> std::result::Result<
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
        String,
    > {
        let settings_svc = self.services.settings.clone();
        bridge(async move {
            let mut prefs = crate::mcp_tool_prefs::load_tool_prefs(&settings_svc).await;
            prefs.set_tool_enabled(&server_id, &tool_name, enabled);
            crate::mcp_tool_prefs::save_tool_prefs(&settings_svc, &prefs).await?;
            Ok(prefs.disabled)
        })
        .await
    }

    pub(crate) async fn mcp_test_impl(
        &self,
        target: tessari_chat_ui::McpTestTarget,
    ) -> std::result::Result<tessari_chat_ui::McpTestReport, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move { crate::mcp_bridge::run_mcp_test(&mgr, &svc, &target).await }).await
    }

    pub(crate) async fn mcp_sign_in_oauth_impl(
        &self,
        server_id: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let opener = self.mcp_oauth_opener.clone();
        bridge(async move {
            mgr.sign_in_oauth(&server_id, |url| opener(url))
                .await
                .map_err(|e| e.to_string())?;
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }
}

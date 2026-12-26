//! Async store actions and overview state application for Settings Plugins UI.

use gpui::Context;

use crate::app::Message;
use crate::plugin_state::{PluginOverviewData, PluginsTab};
use crate::views::RootView;

/// Typed request for a plugin or marketplace store mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PluginActionRequest {
    Scan,
    InstallFolder(String),
    InstallGit(String, Option<String>),
    LinkExternal(String),
    SetEnabled(String, bool),
    Remove(String),
    UpdateGit(String),
    AddMarketplace(String),
    UpdateMarketplace(String),
    RemoveMarketplace(String),
    InstallMarketplaceEntry(String, String),
    SetTrust(String, bool),
    ApplyReview(String),
    ToggleHookItem(String, String, bool),
    ToggleCommandItem(String, String, bool),
    ToggleMcpItem(String, String, bool),
}

impl PluginActionRequest {
    fn opens_installed_tab(&self) -> bool {
        matches!(
            self,
            Self::InstallFolder(_)
                | Self::InstallGit(..)
                | Self::LinkExternal(_)
                | Self::InstallMarketplaceEntry(..)
        )
    }
}

impl RootView {
    /// Applies one fresh overview snapshot into all plugin view fields.
    pub(crate) fn apply_plugin_overview(&mut self, ov: &PluginOverviewData) {
        self.plugin_items = ov.plugins.clone();
        self.plugin_marketplaces = ov.marketplaces.clone();
        self.plugin_commands = ov
            .commands
            .iter()
            .filter(|c| ov.plugins.iter().any(|p| p.id == c.plugin_id && p.enabled))
            .cloned()
            .collect();
    }

    /// Scans home plugins folder on entering Plugins page (falls back to read-only load).
    pub(crate) fn refresh_plugins(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let loaded = match store.scan_plugins().await {
                Ok(ov) => Ok(ov),
                Err(_) => store.load_plugin_overview().await,
            };
            let _ = this.update(&mut *cx, |v, cx| {
                match loaded {
                    Ok(ov) => v.apply_plugin_overview(&ov),
                    Err(e) => v.plugins_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs a plugin/marketplace store operation and refreshes state from its result.
    pub(crate) fn run_plugin_action(&mut self, req: PluginActionRequest, cx: &mut Context<Self>) {
        self.plugins_error = None;
        self.plugins_notice = None;
        let switch_tab = req.opens_installed_tab();
        let is_scan = matches!(req, PluginActionRequest::Scan);
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = match &req {
                PluginActionRequest::Scan => store.scan_plugins().await,
                PluginActionRequest::InstallFolder(p) => {
                    store.install_plugin_folder(p.clone()).await
                }
                PluginActionRequest::InstallGit(u, r) => {
                    store.install_plugin_git(u.clone(), r.clone()).await
                }
                PluginActionRequest::LinkExternal(p) => {
                    store.register_external_plugin(p.clone()).await
                }
                PluginActionRequest::SetEnabled(id, en) => {
                    store.set_plugin_enabled(id.clone(), *en).await
                }
                PluginActionRequest::Remove(id) => store.remove_plugin(id.clone()).await,
                PluginActionRequest::UpdateGit(id) => store.update_plugin_git(id.clone()).await,
                PluginActionRequest::AddMarketplace(s) => store.add_marketplace(s.clone()).await,
                PluginActionRequest::UpdateMarketplace(n) => {
                    store.update_marketplace(n.clone()).await
                }
                PluginActionRequest::RemoveMarketplace(n) => {
                    store.remove_marketplace(n.clone()).await
                }
                PluginActionRequest::InstallMarketplaceEntry(m, e) => {
                    store.install_marketplace_entry(m.clone(), e.clone()).await
                }
                PluginActionRequest::SetTrust(id, t) => {
                    store.set_plugin_command_trust(id.clone(), *t).await
                }
                PluginActionRequest::ApplyReview(id) => {
                    store.apply_plugin_capability_update(id.clone()).await
                }
                PluginActionRequest::ToggleHookItem(p, k, next) => {
                    store
                        .set_plugin_hook_item_enabled(p.clone(), k.clone(), *next)
                        .await
                }
                PluginActionRequest::ToggleCommandItem(p, k, next) => {
                    store
                        .set_plugin_command_item_enabled(p.clone(), k.clone(), *next)
                        .await
                }
                PluginActionRequest::ToggleMcpItem(p, k, next) => {
                    store
                        .set_plugin_mcp_item_enabled(p.clone(), k.clone(), *next)
                        .await
                }
            };
            let refreshed_skills = match &result {
                Ok(_) => store.refresh_skills().await.ok(),
                Err(_) => None,
            };
            let _ = this.update(&mut *cx, |v, cx| {
                if let Some(sk) = refreshed_skills {
                    v.dispatch(Message::SkillsLoaded(sk), cx);
                }
                match result {
                    Ok(ov) => {
                        v.apply_plugin_overview(&ov);
                        if switch_tab {
                            v.plugins_tab = PluginsTab::Installed;
                        }
                        if is_scan {
                            v.plugins_notice = Some(format!(
                                "Scanned plugins folder: {} plugin(s) active/listed.",
                                v.plugin_items.len()
                            ));
                        }
                    }
                    Err(e) => v.plugins_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Syncs active plugin skills/commands/MCP once at startup and refreshes skill and MCP views.
    pub(crate) fn sync_plugins_startup(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let ov = store.sync_plugins_and_skills().await;
            let skills = store.refresh_skills().await.ok();
            let mcp_rows = store.mcp_list().await.ok();
            let _ = this.update(&mut *cx, |v, cx| {
                if let Ok(o) = ov {
                    v.apply_plugin_overview(&o);
                }
                if let Some(sk) = skills {
                    v.dispatch(Message::SkillsLoaded(sk), cx);
                }
                if let Some(rows) = mcp_rows {
                    v.dispatch(
                        Message::McpPage(crate::mcp_state::McpPageMsg::Loaded(rows)),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Toggles one skill registry row from the plugin detail view and refreshes overview flags.
    pub(crate) fn detail_toggle_skill(
        &mut self,
        skill_name: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let row_id = self
            .state
            .skills
            .iter()
            .find(|s| s.name == skill_name)
            .map(|s| s.id.clone())
            .unwrap_or_else(|| skill_name.clone());
        cx.spawn(async move |this, cx| {
            let toggled = store.set_skill_enabled(row_id, enabled).await;
            let ov = store.load_plugin_overview().await.ok();
            let _ = this.update(&mut *cx, |v, cx| match toggled {
                Ok(skills) => {
                    v.dispatch(Message::SkillsLoaded(skills), cx);
                    if let Some(o) = ov {
                        v.apply_plugin_overview(&o);
                    }
                    cx.notify();
                }
                Err(e) => {
                    v.plugins_error = Some(e);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

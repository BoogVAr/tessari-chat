//! Install a single plugin entry from a registered marketplace.

use std::path::{Path, PathBuf};

use tessari_chat_infrastructure::plugins::{load_marketplace, MarketplaceSource};
use tessari_chat_storage::plugins::{PluginOrigin, PluginsService};
use tessari_chat_storage::settings::SettingsService;
use tessari_chat_ui::plugin_state::PluginOverviewData;

use crate::plugin_fs::{copy_dir_excluding_git, looks_like_plugin, new_from_parsed};
use crate::plugin_marketplace::{load_stored, resolve_market_relative};

fn contained_subdir(repo_root: &Path, subdir: &str) -> Result<PathBuf, String> {
    if subdir.split('/').any(|p| p == "..") || subdir.starts_with('/') {
        return Err(format!("marketplace subdir escapes clone: {subdir}"));
    }
    let base = repo_root
        .canonicalize()
        .map_err(|e| format!("canonicalize clone root: {e}"))?;
    let sub = base
        .join(subdir)
        .canonicalize()
        .map_err(|e| format!("canonicalize plugin subdir: {e}"))?;
    if !sub.starts_with(&base) {
        return Err("marketplace subdir symlink escapes clone root".to_string());
    }
    Ok(sub)
}

pub(crate) async fn install_marketplace_entry(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    market_name: &str,
    entry_name: &str,
) -> Result<PluginOverviewData, String> {
    let stored = load_stored(settings).await;
    let sm = stored
        .iter()
        .find(|s| s.name == market_name)
        .ok_or_else(|| format!("marketplace not found: {market_name}"))?;
    let (_, manifest) = load_marketplace(Path::new(&sm.manifest_path))?;
    let entry = manifest
        .entries
        .iter()
        .find(|e| e.name == entry_name)
        .ok_or_else(|| format!("entry {entry_name} not found in marketplace {market_name}"))?;
    if !entry.supported {
        return Err(entry
            .unsupported_reason
            .clone()
            .unwrap_or_else(|| "unsupported marketplace source".to_string()));
    }
    let home_canon = crate::plugin_install::canonical_home(plugins_root)?;
    let dest = home_canon.join(&entry.name);
    if dest.exists() {
        return Err(format!(
            "target plugin folder {} already exists in plugins home; click Scan or Remove it first",
            dest.display()
        ));
    }
    match &entry.source {
        MarketplaceSource::Relative(raw) => {
            let src_dir = resolve_market_relative(
                Path::new(&sm.market_root),
                manifest.plugin_root.as_deref(),
                raw,
            )?;
            if !looks_like_plugin(&src_dir) {
                return Err(format!(
                    "marketplace relative source is not a plugin folder: {raw}"
                ));
            }
            copy_dir_excluding_git(&src_dir, &dest).await?;
            let parsed = match tessari_chat_infrastructure::plugins::parse_plugin_dir(&dest) {
                Ok(p) => p,
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&dest);
                    return Err(e);
                }
            };
            svc.upsert(new_from_parsed(
                &parsed,
                PluginOrigin::Marketplace,
                None,
                None,
            ))
            .await
            .map_err(|e| e.to_string())?;
        }
        MarketplaceSource::Git {
            url,
            reference,
            subdir,
            ..
        } => {
            if let Err(e) = crate::plugin_git::git_clone(url, reference.as_deref(), &dest).await {
                let _ = std::fs::remove_dir_all(&dest);
                return Err(e);
            }
            let plugin_dir = match subdir {
                Some(sub) => match contained_subdir(&dest, sub) {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&dest);
                        return Err(e);
                    }
                },
                None => dest.clone(),
            };
            if !looks_like_plugin(&plugin_dir) {
                let _ = std::fs::remove_dir_all(&dest);
                return Err(
                    "marketplace git entry has no plugin at the configured path".to_string()
                );
            }
            let parsed = match tessari_chat_infrastructure::plugins::parse_plugin_dir(&plugin_dir) {
                Ok(p) => p,
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&dest);
                    return Err(e);
                }
            };
            let git_root = dest
                .canonicalize()
                .ok()
                .map(|p| p.to_string_lossy().into_owned());
            let repo_url = Some(crate::plugin_git::redact_url_userinfo(url));
            svc.upsert(new_from_parsed(
                &parsed,
                PluginOrigin::Marketplace,
                git_root,
                repo_url,
            ))
            .await
            .map_err(|e| e.to_string())?;
        }
        MarketplaceSource::Unsupported => {
            return Err("marketplace source type is not supported for install".to_string());
        }
    }
    crate::plugin_install::finish_overview(svc, settings, plugins_root).await
}

//! Plugin install, update and toggle operations over `PluginsService`.

use std::path::{Path, PathBuf};

use tessari_chat_infrastructure::plugins::parse_plugin_dir;
use tessari_chat_storage::plugins::{PluginOrigin, PluginsService};
use tessari_chat_storage::settings::SettingsService;
use tessari_chat_ui::plugin_state::PluginOverviewData;

use crate::plugin_fs::{check_capability_change, new_from_parsed, safe_folder_slug};
pub(crate) use crate::plugin_fs::{copy_dir_excluding_git, looks_like_plugin, scan_plugins_home};

pub(crate) fn canonical_home(plugins_root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(plugins_root).map_err(|e| format!("create plugins home: {e}"))?;
    plugins_root
        .canonicalize()
        .map_err(|e| format!("canonicalize plugins home: {e}"))
}

pub(crate) async fn finish_overview(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
) -> Result<PluginOverviewData, String> {
    crate::plugin_overview::build_overview(svc, settings, plugins_root, None).await
}

/// Copies `src` into `<plugins root>/<name>` and registers as managed folder.
pub(crate) async fn install_folder_copy(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    src: &str,
) -> Result<PluginOverviewData, String> {
    let src_path = Path::new(src.trim());
    if !looks_like_plugin(src_path) {
        return Err(format!("folder is not a recognizable plugin layout: {src}"));
    }
    let parsed = parse_plugin_dir(src_path)?;
    let home_canon = canonical_home(plugins_root)?;
    let src_canon = src_path
        .canonicalize()
        .map_err(|e| format!("canonicalize source folder: {e}"))?;
    let dest = home_canon.join(&parsed.name);
    if dest.exists() {
        let dest_canon = dest
            .canonicalize()
            .map_err(|e| format!("canonicalize dest: {e}"))?;
        if dest_canon == src_canon {
            svc.upsert(new_from_parsed(
                &parsed,
                PluginOrigin::ManagedFolder,
                None,
                None,
            ))
            .await
            .map_err(|e| e.to_string())?;
            return finish_overview(svc, settings, plugins_root).await;
        }
        return Err(format!(
            "plugin folder {} already exists in plugins home; click Scan to register it or Remove it first",
            dest.display()
        ));
    }
    copy_dir_excluding_git(&src_canon, &dest).await?;
    let installed = parse_plugin_dir(&dest)?;
    svc.upsert(new_from_parsed(
        &installed,
        PluginOrigin::ManagedFolder,
        None,
        None,
    ))
    .await
    .map_err(|e| e.to_string())?;
    finish_overview(svc, settings, plugins_root).await
}

/// Clones `url` from git into `<plugins root>/<repo>` and registers with git_root.
pub(crate) async fn install_plugin_git(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    url: &str,
    reference: Option<&str>,
) -> Result<PluginOverviewData, String> {
    let home_canon = canonical_home(plugins_root)?;
    let dest = home_canon.join(safe_folder_slug(url));
    if dest.exists() {
        return Err(format!(
            "destination folder {} already exists for git clone (choose another repository or Remove existing folder first)",
            dest.display()
        ));
    }
    if let Err(e) = crate::plugin_git::git_clone(url, reference, &dest).await {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(e);
    }
    if !looks_like_plugin(&dest) {
        let _ = std::fs::remove_dir_all(&dest);
        return Err("cloned repository does not contain a recognizable plugin layout".to_string());
    }
    let parsed = parse_plugin_dir(&dest)?;
    let repo_url = crate::plugin_git::redact_url_userinfo(url.trim());
    svc.upsert(new_from_parsed(
        &parsed,
        PluginOrigin::Git,
        Some(parsed.plugin_dir.clone()),
        Some(repo_url),
    ))
    .await
    .map_err(|e| e.to_string())?;
    finish_overview(svc, settings, plugins_root).await
}

/// Registers an existing folder in place (never copies, never git-pulls into user folder).
pub(crate) async fn register_external_plugin(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    path: &str,
) -> Result<PluginOverviewData, String> {
    let p = Path::new(path.trim());
    if !looks_like_plugin(p) {
        return Err(format!("path is not a recognizable plugin folder: {path}"));
    }
    let parsed = parse_plugin_dir(p)?;
    svc.upsert(new_from_parsed(&parsed, PluginOrigin::External, None, None))
        .await
        .map_err(|e| e.to_string())?;
    finish_overview(svc, settings, plugins_root).await
}

/// Sets master plugin enabled flag.
pub(crate) async fn set_plugin_enabled(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    id: &str,
    enabled: bool,
) -> Result<PluginOverviewData, String> {
    svc.set_enabled(id, enabled)
        .await
        .map_err(|e| e.to_string())?;
    finish_overview(svc, settings, plugins_root).await
}

/// Archives plugin registration (Remove keeps all files on disk).
pub(crate) async fn remove_plugin(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    id: &str,
) -> Result<PluginOverviewData, String> {
    svc.archive(id).await.map_err(|e| e.to_string())?;
    finish_overview(svc, settings, plugins_root).await
}

/// Updates a git-managed plugin via `git pull --ff-only` with capability review.
pub(crate) async fn update_plugin_git(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    id: &str,
) -> Result<PluginOverviewData, String> {
    let before = svc
        .get(id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("plugin not found: {id}"))?;
    let git_root = before
        .git_root
        .clone()
        .ok_or_else(|| "plugin is not a git-managed clone (no git_root for pull)".to_string())?;
    crate::plugin_git::git_pull(Path::new(&git_root)).await?;
    let parsed = parse_plugin_dir(Path::new(&before.plugin_dir))?;
    let new_fp = parsed.capability_fingerprint();
    let mut input = new_from_parsed(
        &parsed,
        before.origin,
        Some(git_root),
        before.repo_url.clone(),
    );
    input.enabled = before.enabled;
    let row = svc.scan_upsert(input).await.map_err(|e| e.to_string())?;
    check_capability_change(svc, &row.id, &before.capability_fingerprint, &new_fp).await?;
    finish_overview(svc, settings, plugins_root).await
}

/// Sets external command hook trust (refused while capability review is pending).
pub(crate) async fn set_plugin_command_trust(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    id: &str,
    trust: bool,
) -> Result<PluginOverviewData, String> {
    if trust {
        let row = svc
            .get(id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("plugin not found: {id}"))?;
        if row.pending_capability_review {
            return Err(
                "apply updated capabilities before trusting plugin command hooks".to_string(),
            );
        }
    }
    svc.set_trust(id, trust).await.map_err(|e| e.to_string())?;
    finish_overview(svc, settings, plugins_root).await
}

/// Applies accepted capability update (clears pending review flag).
pub(crate) async fn apply_plugin_capability_update(
    svc: &PluginsService,
    settings: &SettingsService,
    plugins_root: &Path,
    id: &str,
) -> Result<PluginOverviewData, String> {
    let row = svc
        .get(id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("plugin not found: {id}"))?;
    let parsed = parse_plugin_dir(Path::new(&row.plugin_dir))?;
    svc.set_fingerprint(id, parsed.capability_fingerprint())
        .await
        .map_err(|e| e.to_string())?;
    finish_overview(svc, settings, plugins_root).await
}

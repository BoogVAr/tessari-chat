//! Plugin folder copy, layout detection and home/registered folder scanning.

use std::path::{Path, PathBuf};

use tessari_chat_infrastructure::plugins::{parse_plugin_dir, ParsedPlugin};
use tessari_chat_storage::plugins::{NewPlugin, PluginOrigin, PluginsService};

/// Whether directory looks like a plugin layout folder.
pub(crate) fn looks_like_plugin(dir: &Path) -> bool {
    dir.is_dir()
        && (dir.join(".claude-plugin").join("plugin.json").is_file()
            || dir.join(".tessari-plugin").join("plugin.json").is_file()
            || dir.join("skills").is_dir()
            || dir.join("SKILL.md").is_file()
            || dir.join("commands").is_dir()
            || dir.join(".mcp.json").is_file())
}

/// Sanitizes a human string into one safe path component `[A-Za-z0-9._-]`.
pub(crate) fn safe_folder_slug(raw: &str) -> String {
    let last = raw
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("plugin");
    let stem = last.strip_suffix(".git").unwrap_or(last);
    let mut out = String::new();
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let clean = out.trim_matches(|c: char| c == '.' || c == '-').to_string();
    if clean.is_empty() || clean.starts_with('-') {
        format!("plugin-{clean}")
    } else {
        clean.chars().take(64).collect()
    }
}

fn copy_rec(src: &Path, dst: &Path, root_canon: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("read_dir {}: {e}", src.display()))?;
    for entry in rd {
        let entry = entry.map_err(|e| format!("read_dir entry: {e}"))?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        let real = path
            .canonicalize()
            .map_err(|e| format!("canonicalize: {e}"))?;
        if !real.starts_with(root_canon) {
            continue;
        }
        let target = dst.join(&name);
        if real.is_dir() {
            copy_rec(&real, &target, root_canon)?;
        } else if real.is_file() {
            std::fs::copy(&real, &target)
                .map_err(|e| format!("copy {} -> {}: {e}", real.display(), target.display()))?;
        }
    }
    Ok(())
}

/// Recursively copies `src` into `dest` excluding `.git` and symlink escapes.
/// Refuses when `dest` already exists or lies inside `src`.
pub(crate) async fn copy_dir_excluding_git(src: &Path, dest: &Path) -> Result<(), String> {
    let src_c = src
        .canonicalize()
        .map_err(|e| format!("source folder not accessible: {e}"))?;
    if !src_c.is_dir() {
        return Err(format!(
            "source path is not a directory: {}",
            src_c.display()
        ));
    }
    if dest.exists() {
        return Err(format!("target folder already exists: {}", dest.display()));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create target parent: {e}"))?;
        let parent_canon = parent
            .canonicalize()
            .map_err(|e| format!("canonicalize parent: {e}"))?;
        if parent_canon.starts_with(&src_c) {
            return Err("cannot copy plugin folder inside itself".to_string());
        }
    }
    let dest_c = dest.to_path_buf();
    tokio::task::spawn_blocking(move || copy_rec(&src_c, &dest_c, &src_c))
        .await
        .map_err(|e| format!("copy task join error: {e}"))??;
    Ok(())
}

pub(crate) fn new_from_parsed(
    parsed: &ParsedPlugin,
    origin: PluginOrigin,
    git_root: Option<String>,
    repo_url: Option<String>,
) -> NewPlugin {
    NewPlugin {
        name: parsed.name.clone(),
        display_name: parsed.name.clone(),
        description: parsed.description.clone(),
        version: parsed.version.clone(),
        origin,
        plugin_dir: parsed.plugin_dir.clone(),
        git_root,
        repo_url,
        enabled: parsed.default_enabled,
        capability_fingerprint: parsed.capability_fingerprint(),
        last_error: None,
    }
}

/// Applies fingerprint review on metadata updates: when capabilities changed,
/// pauses review and resets external command-hook trust.
pub(crate) async fn check_capability_change(
    svc: &PluginsService,
    id: &str,
    old_fp: &str,
    new_fp: &str,
) -> Result<(), String> {
    if old_fp != new_fp {
        if old_fp.is_empty() {
            svc.set_fingerprint(id, new_fp.to_string())
                .await
                .map_err(|e| e.to_string())?;
        } else {
            svc.set_pending_fingerprint(id, new_fp, true)
                .await
                .map_err(|e| e.to_string())?;
            svc.set_trust(id, false).await.map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Scans home `plugins` folder loose directories and registered non-archived plugin folders.
pub(crate) async fn scan_plugins_home(
    svc: &PluginsService,
    plugins_root: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(plugins_root).map_err(|e| format!("create plugins home: {e}"))?;
    let existing_all = svc.list_all().await.map_err(|e| e.to_string())?;
    let active_rows = svc.list().await.map_err(|e| e.to_string())?;
    // Skip directories that are git_root containers of subdir plugins (they are not the plugin root itself).
    let subdir_git_roots: Vec<PathBuf> = existing_all
        .iter()
        .filter_map(|row| {
            row.git_root.as_ref().and_then(|gr| {
                if gr != &row.plugin_dir {
                    PathBuf::from(gr).canonicalize().ok()
                } else {
                    None
                }
            })
        })
        .collect();
    let mut candidates: Vec<(PathBuf, Option<PluginOrigin>)> = Vec::new();
    for row in &active_rows {
        if let Ok(c) = PathBuf::from(&row.plugin_dir).canonicalize() {
            if c.is_dir() {
                candidates.push((c, Some(row.origin)));
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(plugins_root) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "data" {
                continue;
            }
            let p = entry.path();
            let Ok(c) = p.canonicalize() else { continue };
            if subdir_git_roots.iter().any(|gr| gr == &c) {
                continue;
            }
            if looks_like_plugin(&c) && !candidates.iter().any(|(existing, _)| existing == &c) {
                candidates.push((c, None));
            }
        }
    }
    for (dir, known_origin) in candidates {
        let Ok(parsed) = parse_plugin_dir(&dir) else {
            continue;
        };
        let new_fp = parsed.capability_fingerprint();
        let origin = known_origin.unwrap_or_else(|| {
            if dir.join(".git").exists() {
                PluginOrigin::Git
            } else {
                PluginOrigin::ManagedFolder
            }
        });
        let git_root = match &origin {
            PluginOrigin::Git => {
                let existing_gr = active_rows
                    .iter()
                    .find(|r| r.plugin_dir == parsed.plugin_dir)
                    .and_then(|r| r.git_root.clone());
                existing_gr.or_else(|| Some(parsed.plugin_dir.clone()))
            }
            _ => None,
        };
        let existing_row = svc
            .get(&parsed.plugin_dir)
            .await
            .map_err(|e| e.to_string())?;
        let mut input = new_from_parsed(&parsed, origin, git_root, None);
        if let Some(er) = &existing_row {
            input.repo_url = er.repo_url.clone();
        }
        let row = svc.scan_upsert(input).await.map_err(|e| e.to_string())?;
        check_capability_change(svc, &row.id, &row.capability_fingerprint, &new_fp).await?;
    }
    Ok(())
}

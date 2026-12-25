//! Data-root directory layout and non-destructive relocation of legacy `db/` subdirectories.

use std::fs;
use std::path::{Path, PathBuf};

use tessari_chat_constants::{DB_DIR, DEFAULT_DATA_ROOT, ENGINES_DIR, SKILLS_DIR};
use tessari_chat_storage::engines::EnginesService;

/// Subdirectory name under data root holding app logs.
pub const LOGS_DIR: &str = "logs";
/// Subdirectory name under data root holding bundled system skills.
pub const SYSTEM_SKILLS_DIR: &str = "system-skills";
/// TessariKV `CURRENT` pointer file name used to detect an existing database directory.
const TESSARIKV_CURRENT_FILE: &str = "CURRENT";

/// Resolved application directory layout for one data root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataLayout {
    /// Root holding non-database folders (`engines`, `logs`, `skills`, `models`).
    pub app_base: PathBuf,
    /// Directory opened as the TessariKV database.
    pub db_dir: PathBuf,
    /// Directory for installed engine binaries (`<app_base>/engines`).
    pub engines_dir: PathBuf,
    /// Directory for app event logs (`<app_base>/logs`).
    pub logs_dir: PathBuf,
    /// Directory for user-installed skills (`<app_base>/skills`).
    pub skills_dir: PathBuf,
    /// Directory for bundled system skills (`<app_base>/system-skills`).
    pub system_skills_dir: PathBuf,
}

/// Returns the default data root under a user's home directory (without `db/`).
pub fn default_data_root_from_home(home: &Path) -> PathBuf {
    home.join(DEFAULT_DATA_ROOT)
}

/// Builds a layout where `engines`, `logs` and `skills` sit beside `db/` under `app_base`.
pub fn standard_layout(app_base: PathBuf) -> DataLayout {
    let db_dir = app_base.join(DB_DIR);
    DataLayout {
        app_base: app_base.clone(),
        db_dir,
        engines_dir: app_base.join(ENGINES_DIR),
        logs_dir: app_base.join(LOGS_DIR),
        skills_dir: app_base.join(SKILLS_DIR),
        system_skills_dir: app_base.join(SYSTEM_SKILLS_DIR),
    }
}

/// Resolves layout from an optional `TESSARI_CHAT_DATA_ROOT` value and `HOME` path.
///
/// Fresh directories place the database in `<data root>/db` and everything else
/// beside `db/`. If an environment override already holds TessariKV `CURRENT`
/// files directly at the override root (an older layout), `db_dir` stays at that
/// root so the existing database is never orphaned or moved.
pub fn resolve_layout(env_override: Option<&str>, home: Option<&Path>) -> Option<DataLayout> {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let base = PathBuf::from(trimmed);
            let root_db_exists = base.join(TESSARIKV_CURRENT_FILE).is_file();
            let sub_db_exists = base.join(DB_DIR).join(TESSARIKV_CURRENT_FILE).is_file();
            let mut layout = standard_layout(base);
            if root_db_exists && !sub_db_exists {
                layout.db_dir = layout.app_base.clone();
            }
            return Some(layout);
        }
    }
    home.map(|h| standard_layout(default_data_root_from_home(h)))
}

/// Summary of one startup legacy-relocation pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RelocationSummary {
    /// Number of entries moved out of legacy `db/` subfolders (including merged subdir entries).
    pub moved_entries: usize,
    /// Number of `EnginesService` rows rebound to moved install directories.
    pub rebound_engine_rows: usize,
}

fn move_children_no_overwrite(
    src_dir: &Path,
    dst_dir: &Path,
    moved: &mut usize,
) -> std::io::Result<()> {
    fs::create_dir_all(dst_dir)?;
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        entries.push(entry.path());
    }
    entries.sort();
    for src in entries {
        let Some(name) = src.file_name() else {
            continue;
        };
        let dst = dst_dir.join(name);
        if !dst.exists() {
            fs::rename(&src, &dst)?;
            *moved = moved.saturating_add(1);
        } else if src.is_dir() && dst.is_dir() {
            move_children_no_overwrite(&src, &dst, moved)?;
        }
    }
    // Non-recursive remove: succeeds ONLY when nothing was left behind. Never deletes files.
    let _ = fs::remove_dir(src_dir);
    Ok(())
}

/// Moves legacy `<db>/engines` and `<db>/logs` into data-root sibling folders without overwriting files.
///
/// Engine registry rows are rebound to their new `install_path` only when the old
/// directory was actually moved away (`!old_path.exists()`) and the new path
/// exists, so partially merged collision folders keep their valid old location.
/// TessariKV database files themselves are never moved or deleted.
pub async fn relocate_legacy_db_dirs(
    layout: &DataLayout,
    engines_svc: &EnginesService,
) -> std::io::Result<RelocationSummary> {
    let mut moved = 0usize;
    let legacy_eng = layout.db_dir.join(ENGINES_DIR);
    if legacy_eng != layout.engines_dir && legacy_eng.is_dir() {
        move_children_no_overwrite(&legacy_eng, &layout.engines_dir, &mut moved)?;
    }
    let legacy_logs = layout.db_dir.join(LOGS_DIR);
    if legacy_logs != layout.logs_dir && legacy_logs.is_dir() {
        move_children_no_overwrite(&legacy_logs, &layout.logs_dir, &mut moved)?;
    }

    let mut rebound = 0usize;
    if legacy_eng != layout.engines_dir {
        let rows = engines_svc
            .list()
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        for row in rows {
            if row.install_path.is_empty() {
                continue;
            }
            let old_path = PathBuf::from(&row.install_path);
            if !old_path.starts_with(&legacy_eng) || old_path.exists() {
                continue;
            }
            let Ok(rel) = old_path.strip_prefix(&legacy_eng) else {
                continue;
            };
            if rel.as_os_str().is_empty() {
                continue;
            }
            let candidate = layout.engines_dir.join(rel);
            if candidate.exists() {
                engines_svc
                    .register(
                        row.id,
                        row.kind,
                        row.version,
                        candidate.to_string_lossy().into_owned(),
                        row.source_url,
                    )
                    .await
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
                rebound = rebound.saturating_add(1);
            }
        }
    }

    Ok(RelocationSummary {
        moved_entries: moved,
        rebound_engine_rows: rebound,
    })
}

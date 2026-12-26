//! Skill discovery: parse SKILL.md metadata, scan skill folders, import
//! .zip/.skill/SKILL.MD bundles into the installed-skills directory.

use std::path::{Path, PathBuf};

/// Metadata taken from a skill's SKILL.md.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillMeta {
    /// Display name.
    pub name: String,
    /// One-line description.
    pub description: String,
}

/// Parses SKILL.md text: YAML frontmatter (name/description) when present,
/// otherwise the first `#` heading as the name and the first paragraph as
/// the description. Deliberately tiny — no YAML dependency.
pub fn parse_skill_md(text: &str) -> SkillMeta {
    let frontmatter = text
        .strip_prefix("---")
        .and_then(|rest| rest.split_once("\n---"));
    if let Some((block, _)) = frontmatter {
        let mut name = None;
        let mut description = None;
        for line in block.lines() {
            if let Some((key, value)) = line.split_once(':') {
                let value = value.trim().trim_matches('"').trim_matches('\'');
                match key.trim() {
                    "name" => name = Some(value.to_string()),
                    "description" => description = Some(value.to_string()),
                    _ => {}
                }
            }
        }
        if let Some(name) = name {
            return SkillMeta {
                name,
                description: description.unwrap_or_default(),
            };
        }
    }
    // Fallback: first heading + first paragraph.
    let mut lines = text.lines();
    let name = lines
        .by_ref()
        .find(|line| line.trim_start().starts_with('#'))
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "unnamed skill".to_string());
    let description = lines
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .unwrap_or_default()
        .to_string();
    SkillMeta { name, description }
}

/// Load/validation error for a skill card (`None` when valid).
pub fn skill_load_error(name: &str, skill_md_readable: bool) -> Option<String> {
    if !skill_md_readable {
        return Some("SKILL.md is missing or unreadable in the skill folder".to_string());
    }
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "unnamed skill" {
        return Some(
            "SKILL.md has no valid skill name (frontmatter name or heading required)".to_string(),
        );
    }
    None
}

/// One skill found inside a scanned directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSkill {
    /// Directory holding the skill's SKILL.md.
    pub path: String,
    /// Parsed metadata.
    pub meta: SkillMeta,
}

/// Scans a directory: every direct child containing SKILL.md is a skill.
/// Missing/unreadable directories yield an empty list.
pub fn scan_skills_dir(dir: &Path) -> Vec<FoundSkill> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let skill_file = path.join("SKILL.md");
        if let Ok(text) = std::fs::read_to_string(&skill_file) {
            found.push(FoundSkill {
                path: path.to_string_lossy().into_owned(),
                meta: parse_skill_md(&text),
            });
        }
    }
    found.sort_by(|a, b| a.meta.name.cmp(&b.meta.name));
    found
}

const SKILL_ZIP_MAX_BYTES: u64 = 256 * 1024 * 1024;
const SKILL_ZIP_MAX_ENTRIES: usize = 4096;
const MAX_SKILL_SCAN_DEPTH: usize = 8;
const MAX_SKILL_SCAN_NODES: usize = 4096;

fn is_safe_stem(stem: &str) -> bool {
    if stem.is_empty() || stem.starts_with('.') || stem.chars().any(char::is_control) {
        return false;
    }
    if stem.contains(['/', '\\']) {
        return false;
    }
    let mut components = Path::new(stem).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

fn extract_skill_zip_with_budget(
    file: &Path,
    staging: &Path,
    max_bytes: u64,
    max_entries: usize,
) -> Result<(), String> {
    use std::io::Read as _;
    let archive = std::fs::File::open(file).map_err(|error| error.to_string())?;
    let mut archive = zip::ZipArchive::new(archive).map_err(|error| error.to_string())?;
    if archive.len() > max_entries {
        return Err(format!(
            "skill archive exceeds entry budget of {max_entries}"
        ));
    }
    let mut total_written: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        if entry.is_symlink() {
            return Err(format!(
                "skill archive contains symlink entry: {}",
                entry.name()
            ));
        }
        let relative: PathBuf = entry
            .mangled_name()
            .components()
            .filter(|component| matches!(component, std::path::Component::Normal(_)))
            .collect();
        if relative.as_os_str().is_empty() {
            continue;
        }
        let out = staging.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|error| error.to_string())?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            if total_written >= max_bytes {
                return Err(format!(
                    "skill archive exceeds uncompressed byte budget of {max_bytes}"
                ));
            }
            let remaining = max_bytes.saturating_sub(total_written);
            let cap = remaining.saturating_add(1);
            let mut bounded = (&mut entry).take(cap);
            let mut output = std::fs::File::create(&out).map_err(|error| error.to_string())?;
            let copied =
                std::io::copy(&mut bounded, &mut output).map_err(|error| error.to_string())?;
            total_written = total_written.saturating_add(copied);
            if total_written > max_bytes {
                return Err(format!(
                    "skill archive exceeds uncompressed byte budget of {max_bytes}"
                ));
            }
        }
    }
    Ok(())
}

fn lift_nested_skill_md(staging: &Path) -> Result<(), String> {
    if !staging.join("SKILL.md").is_file() {
        if let Some(lifted) = find_skill_md(staging, 0) {
            let parent = lifted
                .parent()
                .ok_or_else(|| "nested SKILL.md has no parent folder".to_string())?
                .to_path_buf();
            for entry in std::fs::read_dir(&parent)
                .map_err(|error| error.to_string())?
                .flatten()
            {
                let name = entry.file_name();
                if target_entry_exists(&staging.join(&name)) {
                    continue;
                }
                std::fs::rename(entry.path(), staging.join(&name))
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    Ok(())
}

fn target_entry_exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn make_staging_dir(dest_dir: &Path) -> Result<PathBuf, String> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..16_u32 {
        let candidate = dest_dir.join(format!(
            ".skill-staging-{}-{nonce}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("create staging dir {}: {e}", candidate.display())),
        }
    }
    Err("could not allocate fresh staging directory for skill import".to_string())
}

fn prepare_skill_staging(file: &Path, staging: &Path) -> Result<(), String> {
    extract_skill_zip_with_budget(file, staging, SKILL_ZIP_MAX_BYTES, SKILL_ZIP_MAX_ENTRIES)?;
    lift_nested_skill_md(staging)?;
    if !staging.join("SKILL.md").is_file() {
        return Err("skill archive does not contain a SKILL.md file".to_string());
    }
    Ok(())
}

/// Imports a .zip / .skill archive or a SKILL.md file into `dest_dir`:
/// archives extract to `<dest_dir>/<stem>/`, a loose SKILL.md lands in
/// `<dest_dir>/<stem>/SKILL.md`. Returns the created skill directory.
pub fn import_skill_file(file: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let stem = file
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "skill".to_string());
    if !is_safe_stem(&stem) {
        return Err(format!("unsafe skill name stem: {stem:?}"));
    }
    let target = dest_dir.join(&stem);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "refusing symlinked skill target: {}",
                target.display()
            ));
        }
    }
    let extension = file
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "md" => {
            std::fs::create_dir_all(&target).map_err(|error| error.to_string())?;
            std::fs::copy(file, target.join("SKILL.md")).map_err(|error| error.to_string())?;
        }
        "zip" | "skill" => {
            std::fs::create_dir_all(dest_dir).map_err(|error| error.to_string())?;
            let staging = make_staging_dir(dest_dir)?;
            if let Err(error) = prepare_skill_staging(file, &staging) {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(error);
            }
            let mut backup = None;
            if target_entry_exists(&target) {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let backup_dir =
                    dest_dir.join(format!(".skill-backup-{}-{stamp}", std::process::id()));
                std::fs::rename(&target, &backup_dir).map_err(|error| {
                    let _ = std::fs::remove_dir_all(&staging);
                    format!("stage existing skill backup {}: {error}", target.display())
                })?;
                backup = Some(backup_dir);
            }
            if let Err(error) = std::fs::rename(&staging, &target) {
                if let Some(b) = &backup {
                    let _ = std::fs::rename(b, &target);
                }
                let _ = std::fs::remove_dir_all(&staging);
                return Err(format!(
                    "commit skill directory {}: {error}",
                    target.display()
                ));
            }
            if let Some(b) = backup {
                let _ = std::fs::remove_dir_all(&b);
            }
        }
        other => return Err(format!("unsupported skill file type: {other}")),
    }
    Ok(target)
}

/// Depth-bounded, symlink-free search for the first SKILL.md under `dir`.
fn find_skill_md(dir: &Path, depth: usize) -> Option<PathBuf> {
    let mut stack = vec![(dir.to_path_buf(), depth)];
    let mut visited = 0_usize;
    while let Some((current, current_depth)) = stack.pop() {
        if current_depth > MAX_SKILL_SCAN_DEPTH {
            continue;
        }
        visited = visited.saturating_add(1);
        if visited > MAX_SKILL_SCAN_NODES {
            return None;
        }
        let skill = current.join("SKILL.md");
        if std::fs::symlink_metadata(&skill)
            .map(|m| m.is_file())
            .unwrap_or(false)
        {
            return Some(skill);
        }
        if let Ok(entries) = std::fs::read_dir(&current) {
            for entry in entries.flatten() {
                let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
                if is_dir && current_depth < MAX_SKILL_SCAN_DEPTH {
                    stack.push((entry.path(), current_depth.saturating_add(1)));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter() {
        let meta = parse_skill_md("---\nname: writer\ndescription: Writes docs\n---\nbody");
        assert_eq!(meta.name, "writer");
        assert_eq!(meta.description, "Writes docs");
    }

    #[test]
    fn falls_back_to_heading_and_paragraph() {
        let meta = parse_skill_md("# My Skill\n\nDoes useful things.\n\nMore.");
        assert_eq!(meta.name, "My Skill");
        assert_eq!(meta.description, "Does useful things.");
    }

    #[test]
    fn scans_only_children_with_skill_md() {
        let root = std::env::temp_dir().join(format!("skills-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("alpha")).unwrap();
        std::fs::write(root.join("alpha/SKILL.md"), "# Alpha\n\nfirst").unwrap();
        std::fs::create_dir_all(root.join("not-a-skill")).unwrap();
        let found = scan_skills_dir(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].meta.name, "Alpha");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn imports_loose_skill_md() {
        let root = std::env::temp_dir().join(format!("skills-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("mine.md");
        std::fs::write(&file, "# Mine\n\ndesc").unwrap();
        let target = import_skill_file(&file, &root).unwrap();
        assert!(target.join("SKILL.md").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn skill_load_error_flags_unreadable_md_and_unnamed_fallback() {
        assert!(
            skill_load_error("good", false).is_some(),
            "missing/unreadable SKILL.md -> load error"
        );
        assert!(
            skill_load_error("unnamed skill", true).is_some(),
            "fallback unnamed skill -> validation error"
        );
        assert!(
            skill_load_error("   ", true).is_some(),
            "blank name -> validation error"
        );
        assert_eq!(
            skill_load_error("good-name", true),
            None,
            "valid named readable skill has no error"
        );
    }
}

#[cfg(test)]
#[path = "skills_import_tests.rs"]
mod import_tests;

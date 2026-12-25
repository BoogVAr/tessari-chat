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

/// Imports a .zip / .skill archive or a SKILL.md file into `dest_dir`:
/// archives extract to `<dest_dir>/<stem>/`, a loose SKILL.md lands in
/// `<dest_dir>/<stem>/SKILL.md`. Returns the created skill directory.
pub fn import_skill_file(file: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let stem = file
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "skill".to_string());
    let target = dest_dir.join(stem);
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
            let archive = std::fs::File::open(file).map_err(|error| error.to_string())?;
            let mut archive = zip::ZipArchive::new(archive).map_err(|error| error.to_string())?;
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
                // Zip-slip guard: drop parent components and absolute paths.
                let relative = entry
                    .mangled_name()
                    .components()
                    .filter(|component| {
                        matches!(
                            component,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )
                    })
                    .collect::<PathBuf>();
                if relative.as_os_str().is_empty() {
                    continue;
                }
                let out = target.join(relative);
                if entry.is_dir() {
                    std::fs::create_dir_all(&out).map_err(|error| error.to_string())?;
                } else {
                    if let Some(parent) = out.parent() {
                        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    let mut output =
                        std::fs::File::create(&out).map_err(|error| error.to_string())?;
                    std::io::copy(&mut entry, &mut output).map_err(|error| error.to_string())?;
                }
            }
            // An archive may nest the skill one level down; if there is no
            // SKILL.md at the root, lift the first nested one.
            if !target.join("SKILL.md").exists() {
                if let Some(lifted) = find_skill_md(&target) {
                    let lifted = lifted
                        .parent()
                        .expect("find_skill_md returns the file itself")
                        .to_path_buf();
                    for entry in std::fs::read_dir(&lifted)
                        .map_err(|error| error.to_string())?
                        .flatten()
                    {
                        let name = entry.file_name();
                        if target.join(&name).exists() {
                            continue;
                        }
                        std::fs::rename(entry.path(), target.join(&name))
                            .map_err(|error| error.to_string())?;
                    }
                }
            }
        }
        other => return Err(format!("unsupported skill file type: {other}")),
    }
    Ok(target)
}

/// Depth-bounded search for the first SKILL.md under `dir`.
fn find_skill_md(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let skill = current.join("SKILL.md");
        if skill.is_file() {
            return Some(skill);
        }
        if let Ok(entries) = std::fs::read_dir(&current) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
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

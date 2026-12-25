//! Skill loading (`skill`), reference reading (`read_skill_ref`) and `todo_write` for dsh surface.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::fs_ops;

const SKILL_BODY_MAX_CHARS: usize = 96_000;

/// A registered skill visible to the skill tools: name, description and folder.
#[derive(Debug, Clone)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub folder: PathBuf,
}

fn escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

fn escape_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn render_skill_content(name: &str, folder: &Path, body: &str) -> String {
    let capped = if body.chars().count() > SKILL_BODY_MAX_CHARS {
        let head: String = body.chars().take(SKILL_BODY_MAX_CHARS).collect();
        format!("{head}\n\n[skill body capped at {SKILL_BODY_MAX_CHARS} chars]")
    } else {
        body.to_string()
    };
    [
        format!("<skill_content name=\"{}\">", escape_attr(name)),
        "<skill_resources>".to_string(),
        format!("Base directory for this skill: {}", escape_text(&folder.display().to_string())),
        "Resolve relative paths mentioned by this skill against the base directory before using them. Load referenced resources only as needed.".to_string(),
        "</skill_resources>".to_string(),
        String::new(),
        "<skill_instructions>".to_string(),
        capped,
        "</skill_instructions>".to_string(),
        "</skill_content>".to_string(),
    ]
    .join("\n")
}

fn find_skill<'a>(skills: &'a [SkillEntry], needle: &str) -> Option<&'a SkillEntry> {
    let trimmed = needle.trim();
    skills.iter().find(|s| s.name == trimmed).or_else(|| {
        skills.iter().find(|s| {
            s.name.eq_ignore_ascii_case(trimmed) || s.folder.as_path() == Path::new(trimmed)
        })
    })
}

fn unknown_skill(skills: &[SkillEntry], needle: &str) -> String {
    let names: Vec<&str> = skills.iter().map(|s| s.name.as_str()).collect();
    if names.is_empty() {
        format!("skill \"{needle}\" is unknown or no longer available (no skills registered)")
    } else {
        format!(
            "skill \"{needle}\" is unknown or no longer available. Available: {}",
            names.join(", ")
        )
    }
}

/// Executes skill-registry tools: `skill` (dsh) and our only extra `read_skill_ref`.
pub fn execute_skill_tool(
    name: &str,
    arguments_json: &str,
    skills: &[SkillEntry],
) -> Result<String, String> {
    let raw_args = if arguments_json.trim().is_empty() {
        "{}"
    } else {
        arguments_json
    };
    let args: Value = serde_json::from_str(raw_args).map_err(|e| format!("bad arguments: {e}"))?;
    match name {
        "skill" => {
            let skill_name = args
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "skill name must be a string".to_string())?;
            let skill =
                find_skill(skills, skill_name).ok_or_else(|| unknown_skill(skills, skill_name))?;
            let body = fs_ops::read_text_plain(&skill.folder.join("SKILL.md"))?;
            Ok(render_skill_content(&skill.name, &skill.folder, &body))
        }
        "read_skill_ref" => {
            let needle = args.get("skill").and_then(Value::as_str).unwrap_or("");
            let skill = find_skill(skills, needle).ok_or_else(|| unknown_skill(skills, needle))?;
            let relative_raw = args.get("file").and_then(Value::as_str).unwrap_or("");
            let relative = if relative_raw.trim().is_empty() {
                "SKILL.md"
            } else {
                relative_raw
            };
            let joined = normalize(&skill.folder.join(relative));
            let canonical = joined.canonicalize().unwrap_or_else(|_| normalize(&joined));
            let root = skill
                .folder
                .canonicalize()
                .unwrap_or_else(|_| normalize(&skill.folder));
            if canonical != root && !canonical.starts_with(&root) {
                return Err(format!("file escapes the skill folder: {relative}"));
            }
            match args.get("start_line").and_then(Value::as_u64) {
                None => fs_ops::read_text_plain(&joined),
                Some(start) => {
                    let end = args
                        .get("end_line")
                        .and_then(Value::as_u64)
                        .unwrap_or(u64::MAX);
                    fs_ops::read_line_slice(&joined, start.max(1), end)
                }
            }
        }
        other => Err(format!("unknown skill tool: {other}")),
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Validates dsh `todo_write` items (`todos` array, unique trimmed non-blank content)
/// and renders exact dsh summary: `"Updated todo list: P pending, I in progress, C completed."`
pub fn execute_todo_write(arguments_json: &str) -> Result<String, String> {
    let args: Value =
        serde_json::from_str(arguments_json).map_err(|e| format!("bad arguments: {e}"))?;
    let items = args
        .get("todos")
        .and_then(Value::as_array)
        .ok_or_else(|| "todos must be an array".to_string())?;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut pending: u64 = 0;
    let mut in_progress: u64 = 0;
    let mut completed: u64 = 0;
    for item in items {
        let content = item
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .ok_or_else(|| "invalid todo: `content` must be a non-empty string".to_string())?;
        if !seen.insert(content.to_string()) {
            return Err(format!("invalid todos: duplicate content {content:?}"));
        }
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .ok_or_else(|| "invalid todo: `status` must be a string".to_string())?;
        match status {
            "pending" => pending = pending.saturating_add(1),
            "in_progress" => in_progress = in_progress.saturating_add(1),
            "completed" => completed = completed.saturating_add(1),
            other => {
                return Err(format!(
                    "invalid todo status {other:?} (expected pending, in_progress, or completed)"
                ));
            }
        }
    }
    Ok(format!(
        "Updated todo list: {pending} pending, {in_progress} in progress, {completed} completed."
    ))
}

/// Discovers skill entries from our skill folders (`search_dirs`) and explicit custom folders.
pub fn discover_skill_entries(
    search_dirs: &[std::path::PathBuf],
    custom_folders: &[std::path::PathBuf],
) -> Vec<SkillEntry> {
    use std::collections::BTreeSet;
    let mut out: Vec<SkillEntry> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push_entry = |entry: SkillEntry| {
        if seen.insert(entry.name.clone()) {
            out.push(entry);
        }
    };
    for dir in search_dirs {
        for found in crate::skills::scan_skills_dir(dir) {
            push_entry(SkillEntry {
                name: found.meta.name,
                description: found.meta.description,
                folder: std::path::PathBuf::from(found.path),
            });
        }
    }
    for custom in custom_folders {
        let skill_md = custom.join("SKILL.md");
        if let Ok(text) = std::fs::read_to_string(&skill_md) {
            let meta = crate::skills::parse_skill_md(&text);
            push_entry(SkillEntry {
                name: meta.name,
                description: meta.description,
                folder: custom.clone(),
            });
        } else {
            for found in crate::skills::scan_skills_dir(custom) {
                push_entry(SkillEntry {
                    name: found.meta.name,
                    description: found.meta.description,
                    folder: std::path::PathBuf::from(found.path),
                });
            }
        }
    }
    out
}

/// Skill tool runner that searches our/custom folders by name on cache miss.
pub fn execute_skill_tool_searching(
    name: &str,
    arguments_json: &str,
    skills: &[SkillEntry],
    search_dirs: &[std::path::PathBuf],
    custom_folders: &[std::path::PathBuf],
    excluded_folders: &[std::path::PathBuf],
    excluded_names: &[String],
) -> Result<String, String> {
    let mut merged = skills.to_vec();
    for found in discover_skill_entries(search_dirs, custom_folders) {
        if excluded_folders.iter().any(|d| d == &found.folder)
            || excluded_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(&found.name))
        {
            continue;
        }
        if !merged.iter().any(|s| s.name == found.name) {
            merged.push(found);
        }
    }
    execute_skill_tool(name, arguments_json, &merged)
}

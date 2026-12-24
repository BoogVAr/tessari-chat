//! Strata-style `groupLine` summary grammar and per-family row label helpers.

use serde_json::Value;

fn kind_of(name: &str) -> Option<usize> {
    Some(match name {
        "bash" | "shell" | "run_command" | "pwsh" => 0,
        "read" | "read_image" | "read_file" => 1,
        "write" | "write_file" => 2,
        "edit" | "edit_file" | "str_replace_editor" => 3,
        "glob" | "grep" | "find_files" | "search_in_files" => 4,
        "web_fetch" | "web_search" => 5,
        "subagent" | "subagent_fork" => 6,
        "todo_write" | "present" => return None,
        _ => 7,
    })
}

pub fn group_line_for_tools(tool_names: &[&str], failed: usize) -> String {
    const ORDER_VERBS: [(&str, &str, &str, &str); 8] = [
        ("Ran", "ran", "command", "commands"),
        ("Read", "read", "file", "files"),
        ("Wrote", "wrote", "file", "files"),
        ("Edited", "edited", "file", "files"),
        ("Searched", "searched", "search", "searches"),
        ("Looked up", "looked up", "web page", "web pages"),
        ("Started", "started", "helper", "helpers"),
        ("Used", "used", "tool", "tools"),
    ];
    let mut counts = [0usize; 8];
    for name in tool_names {
        if let Some(k) = kind_of(name) {
            counts[k] += 1;
        }
    }
    let mut parts = Vec::new();
    for (i, (first_verb, rest_verb, one, many)) in ORDER_VERBS.iter().enumerate() {
        let n = counts[i];
        if n == 0 {
            continue;
        }
        let verb = if parts.is_empty() {
            *first_verb
        } else {
            *rest_verb
        };
        let noun = if n == 1 { *one } else { *many };
        let qty = if n == 1 {
            "a".to_string()
        } else {
            n.to_string()
        };
        parts.push(format!("{verb} {qty} {noun}"));
    }
    let mut line = parts.join(", ");
    if failed > 0 && !line.is_empty() {
        line = format!("{line} ({failed} failed)");
    }
    line
}

pub fn row_verb(name: &str) -> String {
    match name {
        "bash" | "shell" | "run_command" => "Bash".to_string(),
        "read" | "read_file" => "Read".to_string(),
        "write" | "write_file" => "Write".to_string(),
        "edit" | "edit_file" | "str_replace_editor" => "Edit".to_string(),
        "glob" | "find_files" | "list_files" => "Glob".to_string(),
        "grep" | "search_in_files" => "Grep".to_string(),
        "skill" => "Skill".to_string(),
        "read_skill_ref" => "Skill ref".to_string(),
        "todo_write" => "Todo".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Tool".to_string(),
            }
        }
    }
}

fn clean_excerpt(raw: &str) -> String {
    let flat: String = raw.chars().filter(|c| *c != '\n' && *c != '\r').collect();
    flat.trim().chars().take(64).collect()
}

pub fn target_from_args(name: &str, arguments: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(arguments) else {
        return String::new();
    };
    let get = |key: &str| value.get(key).and_then(Value::as_str);
    let found = match name {
        "bash" | "shell" | "run_command" => get("description").or_else(|| get("command")),
        "read" | "write" | "edit" | "read_file" | "write_file" | "edit_file"
        | "str_replace_editor" => get("file_path").or_else(|| get("path")),
        "glob" | "grep" | "find_files" | "search_in_files" => {
            get("pattern").or_else(|| get("path"))
        }
        "skill" | "list_skills" => get("name"),
        "read_skill_ref" => match (get("skill"), get("file")) {
            (Some(skill), Some(file)) if !file.is_empty() => {
                return clean_excerpt(&format!("{skill}/{file}"));
            }
            (Some(skill), _) => Some(skill),
            _ => None,
        },
        _ => None,
    };
    found.map(clean_excerpt).unwrap_or_default()
}

pub fn write_size_label(name: &str, arguments: &str) -> Option<String> {
    let value: Value = serde_json::from_str(arguments).ok()?;
    let body = match name {
        "write" | "write_file" => value.get("content")?.as_str()?,
        "edit" | "edit_file" => value.get("new_string")?.as_str()?,
        _ => return None,
    };
    let bytes = u64::try_from(body.len()).unwrap_or(u64::MAX);
    Some(tessari_chat_core::engines::tool_draft::format_draft_size(
        bytes,
    ))
}

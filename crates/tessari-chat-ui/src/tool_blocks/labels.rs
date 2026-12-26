//! Strata-style `groupLine` summary grammar and per-family row label helpers.

use serde_json::Value;

use super::live::compact_target_label;

fn kind_of(name: &str) -> Option<usize> {
    Some(match name {
        "bash" | "shell" | "run_command" | "pwsh" => 0,
        "read" | "read_image" | "read_file" => 1,
        "write" | "write_file" => 2,
        "edit" | "edit_file" | "str_replace_editor" | "NotebookEdit" => 3,
        "glob" | "grep" | "find_files" | "search_in_files" => 4,
        "web_fetch" | "web_search" => 5,
        "subagent" | "subagent_fork" => 6,
        "todo_write" | "present" | "ReportFindings" | "plugin_hook" => return None,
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
    let hook_count = tool_names
        .iter()
        .filter(|name| **name == "plugin_hook")
        .count();
    if hook_count == 1 {
        parts.push("1 hook fired".to_string());
    } else if hook_count > 1 {
        parts.push(format!("{hook_count} hooks fired"));
    }
    let mut line = parts.join(", ");
    if failed > 0 && !line.is_empty() {
        if hook_count == tool_names.len() {
            line = format!("{line} ({failed} blocked)");
        } else {
            line = format!("{line} ({failed} failed)");
        }
    }
    line
}

pub fn row_verb(name: &str) -> String {
    match name {
        "bash" | "shell" | "run_command" => "Bash".to_string(),
        "read" | "read_file" => "Read".to_string(),
        "write" | "write_file" => "Write".to_string(),
        "edit" | "edit_file" => "Edit".to_string(),
        "str_replace_editor" => "Editor".to_string(),
        "glob" | "find_files" | "list_files" => "Glob".to_string(),
        "grep" | "search_in_files" => "Grep".to_string(),
        "skill" => "Skill".to_string(),
        "list_skills" => "Skills".to_string(),
        "read_skill_ref" => "Skill ref".to_string(),
        "plugin_hook" => "Hook fired".to_string(),
        "todo_write" => "Todo".to_string(),
        "job_output" => "Job output".to_string(),
        "job_list" => "Jobs".to_string(),
        "job_kill" => "Stop job".to_string(),
        "get_goal" => "Goal".to_string(),
        "create_goal" => "Goal set".to_string(),
        "update_goal" => "Goal".to_string(),
        "present" => "Present".to_string(),
        "working_directory" | "get_working_dir" => "Working dir".to_string(),
        "read_image" => "Image".to_string(),
        "web_fetch" => "Fetch".to_string(),
        "web_search" => "Search web".to_string(),
        "ask_user_question" => "Ask user".to_string(),
        "terminal_open" => "Terminal".to_string(),
        "terminal_send" => "Terminal input".to_string(),
        "terminal_read" => "Terminal read".to_string(),
        "terminal_signal" => "Terminal signal".to_string(),
        "terminal_close" => "Terminal close".to_string(),
        "terminal_list" => "Terminals".to_string(),
        "load_workspace_dependencies" => "Python env".to_string(),
        "subagent" => "Subagent".to_string(),
        "subagent_fork" => "Fork subagent".to_string(),
        "list_agents" => "Agents".to_string(),
        "send_message" => "Message agent".to_string(),
        "interrupt_agent" => "Interrupt agent".to_string(),
        "list_subagent_models" => "Child models".to_string(),
        "workflow" => "Workflow".to_string(),
        "draw_table" => "Table".to_string(),
        "NotebookEdit" => "Edit notebook".to_string(),
        "ReportFindings" => "Report findings".to_string(),
        other => {
            let spaced = other.replace('_', " ");
            let mut chars = spaced.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Tool".to_string(),
            }
        }
    }
}

fn clean_excerpt(raw: &str) -> String {
    let flat: String = raw.chars().filter(|c| *c != '\n' && *c != '\r').collect();
    flat.trim().chars().take(80).collect()
}

fn get_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

fn get_u64(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn basename_of(path: &str) -> String {
    let clean = path.trim_end_matches('/');
    clean.rsplit('/').next().unwrap_or(clean).to_string()
}

fn target_or_fallback(value: &Value, key: &str, fallback: &str) -> String {
    get_str(value, key)
        .map(clean_excerpt)
        .unwrap_or_else(|| fallback.to_string())
}

pub fn target_from_args(name: &str, arguments: &str) -> String {
    // Dynamic per-tool argument JSON: shapes vary by R-005 tool contract, parsed once per row model.
    let value: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    match name {
        "bash" | "shell" | "run_command" => get_str(&value, "description")
            .or_else(|| get_str(&value, "command"))
            .map(clean_excerpt)
            .unwrap_or_else(|| "command".to_string()),
        "read" | "read_file" => {
            let path = get_str(&value, "file_path")
                .or_else(|| get_str(&value, "path"))
                .map(compact_target_label)
                .unwrap_or_default();
            if get_u64(&value, "offset").is_some() || get_u64(&value, "limit").is_some() {
                let start = get_u64(&value, "offset").unwrap_or(1).max(1);
                let limit = get_u64(&value, "limit").unwrap_or(2000);
                let end = start.saturating_add(limit).saturating_sub(1);
                format!("{path} (lines {start}-{end})")
            } else {
                path
            }
        }
        "read_image" => target_or_fallback(&value, "file_path", "image"),
        "write" | "write_file" => get_str(&value, "file_path")
            .map(compact_target_label)
            .unwrap_or_else(|| "file".to_string()),
        "edit" | "edit_file" => {
            let path = get_str(&value, "file_path")
                .map(compact_target_label)
                .unwrap_or_else(|| "file".to_string());
            if value.get("replace_all").and_then(Value::as_bool) == Some(true) {
                format!("{path} (all matches)")
            } else {
                path
            }
        }
        "str_replace_editor" => {
            let path = get_str(&value, "path")
                .map(clean_excerpt)
                .unwrap_or_default();
            let cmd = get_str(&value, "command").unwrap_or("view");
            if path.is_empty() {
                format!("Editor ({cmd})")
            } else {
                format!("{path} ({cmd})")
            }
        }
        "glob" | "find_files" | "list_files" => {
            let pat = target_or_fallback(&value, "pattern", "*");
            match get_str(&value, "path") {
                Some(dir) if !dir.trim().is_empty() => format!("{pat} in {}", clean_excerpt(dir)),
                _ => pat,
            }
        }
        "grep" | "search_in_files" => {
            let pat = target_or_fallback(&value, "pattern", "");
            let dir = get_str(&value, "path")
                .map(clean_excerpt)
                .unwrap_or_else(|| ".".to_string());
            let mut t = format!("/{pat}/ in {dir}");
            if let Some(inc) = get_str(&value, "include") {
                t.push_str(&format!(" ({})", clean_excerpt(inc)));
            }
            t
        }
        "skill" => target_or_fallback(&value, "name", "skill"),
        "list_skills" => target_or_fallback(&value, "name", "all skills"),
        "read_skill_ref" => {
            let skill = get_str(&value, "skill").unwrap_or("skill");
            let file = get_str(&value, "file").unwrap_or("SKILL.md");
            let mut base = format!("{}/{}", clean_excerpt(skill), clean_excerpt(file));
            if get_u64(&value, "start_line").is_some() || get_u64(&value, "end_line").is_some() {
                let start = get_u64(&value, "start_line").unwrap_or(1).max(1);
                let end = get_u64(&value, "end_line").unwrap_or(start).max(start);
                base.push_str(&format!(" (lines {start}-{end})"));
            }
            base
        }
        "todo_write" => match value.get("todos").and_then(Value::as_array) {
            Some(todos) => format!("{} tasks", todos.len()),
            None => "task list".to_string(),
        },
        "job_output" => target_or_fallback(&value, "job_id", "job"),
        "job_list" => "session jobs".to_string(),
        "job_kill" => {
            let id = target_or_fallback(&value, "job_id", "job");
            match get_str(&value, "reason") {
                Some(r) if !r.trim().is_empty() => format!("{id} - {}", clean_excerpt(r)),
                _ => id,
            }
        }
        "get_goal" => "current goal".to_string(),
        "create_goal" => target_or_fallback(&value, "objective", "new goal"),
        "update_goal" => {
            let action = get_str(&value, "action").unwrap_or("update");
            let subj = get_str(&value, "objective")
                .or_else(|| get_str(&value, "goal_id"))
                .map(clean_excerpt);
            match subj {
                Some(s) if !s.is_empty() => format!("{action}: {s}"),
                _ => action.to_string(),
            }
        }
        "present" => {
            if let Some(files) = value.get("files").and_then(Value::as_array) {
                if let Some(first_path) = files
                    .first()
                    .and_then(|f| f.get("path"))
                    .and_then(Value::as_str)
                {
                    let base = basename_of(first_path);
                    if files.len() > 1 {
                        return format!("{base} (+{} more)", files.len() - 1);
                    }
                    return base;
                }
            }
            "files".to_string()
        }
        "working_directory" | "get_working_dir" => {
            target_or_fallback(&value, "cd", "current directory")
        }
        "web_fetch" => target_or_fallback(&value, "url", "web page"),
        "web_search" => {
            if let Some(queries) = value.get("queries").and_then(Value::as_array) {
                if let Some(q0) = queries.first().and_then(Value::as_str) {
                    let first = clean_excerpt(q0);
                    if queries.len() > 1 {
                        return format!("{first} (+{} more)", queries.len() - 1);
                    }
                    return first;
                }
            }
            "web search".to_string()
        }
        "ask_user_question" => match value.get("questions").and_then(Value::as_array) {
            Some(qs) => format!("{} questions", qs.len()),
            None => "user questions".to_string(),
        },
        "terminal_open" => get_str(&value, "name")
            .or_else(|| get_str(&value, "type"))
            .map(clean_excerpt)
            .unwrap_or_else(|| "new terminal".to_string()),
        "terminal_send" => {
            let sid = get_str(&value, "sessionId").unwrap_or("terminal");
            let text = get_str(&value, "text")
                .and_then(|t| t.lines().next())
                .map(clean_excerpt)
                .unwrap_or_default();
            if text.is_empty() {
                clean_excerpt(sid)
            } else {
                format!("{}: {text}", clean_excerpt(sid))
            }
        }
        "terminal_read" => {
            let sid = get_str(&value, "sessionId").unwrap_or("terminal");
            match get_u64(&value, "offset") {
                Some(off) => format!("{sid} (offset {off})"),
                None => clean_excerpt(sid),
            }
        }
        "terminal_signal" => {
            let sig = target_or_fallback(&value, "signal", "signal");
            let sid = target_or_fallback(&value, "sessionId", "terminal");
            format!("{sig} to {sid}")
        }
        "terminal_close" => target_or_fallback(&value, "sessionId", "terminal"),
        "terminal_list" => "all terminals".to_string(),
        "load_workspace_dependencies" => "Python environment".to_string(),
        "subagent" | "subagent_fork" => get_str(&value, "description")
            .or_else(|| get_str(&value, "prompt"))
            .map(clean_excerpt)
            .unwrap_or_else(|| "child agent".to_string()),
        "list_agents" => target_or_fallback(&value, "scope", "children"),
        "send_message" => {
            let id = get_str(&value, "agent_id").unwrap_or("agent");
            match get_str(&value, "message") {
                Some(m) => format!("{}: {}", clean_excerpt(id), clean_excerpt(m)),
                None => clean_excerpt(id),
            }
        }
        "interrupt_agent" => target_or_fallback(&value, "agent_id", "agent"),
        "list_subagent_models" => match (get_str(&value, "provider"), get_str(&value, "model")) {
            (Some(p), Some(m)) => format!("{p}/{m}"),
            (Some(p), None) => clean_excerpt(p),
            _ => "child model routes".to_string(),
        },
        "workflow" => {
            let name = value
                .get("meta")
                .and_then(|m| m.get("name"))
                .and_then(Value::as_str)
                .map(clean_excerpt)
                .unwrap_or_else(|| "workflow".to_string());
            if value.get("run_in_background").and_then(Value::as_bool) == Some(true) {
                format!("{name} (background)")
            } else {
                name
            }
        }
        "draw_table" => {
            if let Some(title) = get_str(&value, "title") {
                clean_excerpt(title)
            } else {
                let first_col = value
                    .get("columns")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let col = clean_excerpt(first_col);
                let cols = value
                    .get("columns")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0);
                let rows = value
                    .get("rows")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0);
                if col.is_empty() {
                    format!("{cols} columns x {rows} rows")
                } else {
                    format!("{col} ({cols} columns x {rows} rows)")
                }
            }
        }
        "NotebookEdit" => {
            let path = get_str(&value, "notebook_path")
                .map(clean_excerpt)
                .unwrap_or_else(|| "notebook".to_string());
            match get_str(&value, "edit_mode").unwrap_or("replace") {
                "insert" => format!("{path} (insert)"),
                "delete" => format!("{path} (delete)"),
                _ => path,
            }
        }
        "ReportFindings" => match value.get("findings").and_then(Value::as_array) {
            Some(f) => format!("{} findings", f.len()),
            None => "findings".to_string(),
        },
        other if other.starts_with("terminal_") => {
            target_or_fallback(&value, "sessionId", "terminal")
        }
        _ => String::new(),
    }
}

pub fn write_size_label(name: &str, arguments: &str) -> Option<String> {
    let value: Value = serde_json::from_str(arguments).ok()?;
    let body = match name {
        "write" | "write_file" => value.get("content")?.as_str()?,
        "edit" | "edit_file" => value.get("new_string")?.as_str()?,
        _ => return None,
    };
    let bytes = u64::try_from(body.len()).unwrap_or(u64::MAX);
    if bytes == 0 {
        return None;
    }
    Some(tessari_chat_core::engines::tool_draft::format_draft_size(
        bytes,
    ))
}

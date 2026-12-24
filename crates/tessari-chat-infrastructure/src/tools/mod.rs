//! Chat tools: a file-tools registry scoped to the chat's working
//! directory. The model sees the working dir ONLY through these tools —
//! every path is resolved inside it.

mod fs;
mod search;
mod xml_call;

use std::path::{Component, Path, PathBuf};

pub use xml_call::extract_tool_calls;

use tessari_chat_core::engines::ToolSpec;

/// Every tool offered to the model, in strict OpenAI function schema shape
/// (`type: "object"`, typed `properties`, explicit `required` list).
pub fn tool_specs() -> Vec<ToolSpec> {
    use serde_json::json;
    let schema = |props: serde_json::Value, required: &[&str]| -> String {
        json!({
            "type": "object",
            "properties": props,
            "required": required,
        })
        .to_string()
    };
    let path_prop = || json!({"type": "string", "description": "Path relative to the working directory (empty = working directory)"});
    let req_path_prop =
        || json!({"type": "string", "description": "Path relative to the working directory"});
    let to_prop = || json!({"type": "string", "description": "Destination path"});
    let content_prop = || json!({"type": "string", "description": "Text content"});
    let range_props = || {
        json!({
            "start_line": {"type": "integer", "description": "1-indexed first line (optional)"},
            "end_line": {"type": "integer", "description": "1-indexed last line, inclusive (optional)"}
        })
    };
    let mut skill_file_props = json!({
        "skill": {"type": "string", "description": "Exact skill name from list_skills"},
        "file": {"type": "string", "description": "File relative to the skill folder, e.g. SKILL.md or references/foo.md (default SKILL.md when omitted)"}
    });
    for (k, v) in range_props().as_object().into_iter().flatten() {
        skill_file_props[k] = v.clone();
    }
    vec![
        ToolSpec {
            name: "list_files".to_string(),
            description: "Lists files and folders in a directory (empty path = the working directory).".to_string(),
            parameters_json: schema(json!({"path": path_prop(), "recursive": {"type": "boolean"}}), &[]),
        },
        ToolSpec {
            name: "read_file".to_string(),
            description: "Reads a whole text file (up to 2 MB) and returns its content. For large files prefer read_lines.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop()}), &["path"]),
        },
        ToolSpec {
            name: "read_lines".to_string(),
            description: "Reads a line range (1-indexed, inclusive) from a text file — use instead of read_file for large files.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "start_line": {"type": "integer"}, "end_line": {"type": "integer"}}), &["path"]),
        },
        ToolSpec {
            name: "head_file".to_string(),
            description: "Returns the first n lines of a text file (default 20).".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "n": {"type": "integer"}}), &["path"]),
        },
        ToolSpec {
            name: "tail_file".to_string(),
            description: "Returns the last n lines of a text file (default 20).".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "n": {"type": "integer"}}), &["path"]),
        },
        ToolSpec {
            name: "count_lines".to_string(),
            description: "Counts the lines in a text file.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop()}), &["path"]),
        },
        ToolSpec {
            name: "file_info".to_string(),
            description: "Shows type, size and modification time of a file or directory.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop()}), &["path"]),
        },
        ToolSpec {
            name: "file_exists".to_string(),
            description: "Checks whether a path exists; answers file, directory or missing.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop()}), &["path"]),
        },
        ToolSpec {
            name: "write_file".to_string(),
            description: "Writes text into a file (creating or overwriting it).".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "content": content_prop()}), &["path", "content"]),
        },
        ToolSpec {
            name: "append_file".to_string(),
            description: "Appends text to the end of a file (creating it if needed).".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "content": content_prop()}), &["path", "content"]),
        },
        ToolSpec {
            name: "edit_file".to_string(),
            description: "Replaces an exact text occurrence in a file; refuses when the text occurs more than once unless all=true.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "old_text": {"type": "string", "description": "Exact text to find"}, "new_text": content_prop(), "all": {"type": "boolean"}}), &["path", "old_text", "new_text"]),
        },
        ToolSpec {
            name: "create_dir".to_string(),
            description: "Creates a directory (including parents).".to_string(),
            parameters_json: schema(json!({"path": req_path_prop()}), &["path"]),
        },
        ToolSpec {
            name: "delete_file".to_string(),
            description: "Deletes a file or an empty directory.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop()}), &["path"]),
        },
        ToolSpec {
            name: "move_file".to_string(),
            description: "Moves or renames a file or directory.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "to": to_prop()}), &["path", "to"]),
        },
        ToolSpec {
            name: "copy_file".to_string(),
            description: "Copies a file to a new path.".to_string(),
            parameters_json: schema(json!({"path": req_path_prop(), "to": to_prop()}), &["path", "to"]),
        },
        ToolSpec {
            name: "find_files".to_string(),
            description: "Finds files and folders whose name contains a text pattern (case-insensitive).".to_string(),
            parameters_json: schema(json!({"path": path_prop(), "pattern": {"type": "string", "description": "Name fragment to search for"}}), &["pattern"]),
        },
        ToolSpec {
            name: "search_in_files".to_string(),
            description: "Searches file contents for a text query (case-insensitive); returns path:line matches.".to_string(),
            parameters_json: schema(json!({"path": path_prop(), "query": {"type": "string", "description": "Text to search for"}, "extension": {"type": "string", "description": "Optional extension filter, e.g. rs"}, "max_results": {"type": "integer"}}), &["query"]),
        },
        ToolSpec {
            name: "dir_tree".to_string(),
            description: "Shows the directory structure as an indented tree (max depth 8).".to_string(),
            parameters_json: schema(json!({"path": path_prop(), "max_depth": {"type": "integer"}}), &[]),
        },
        ToolSpec {
            name: "list_recent".to_string(),
            description: "Lists the most recently modified files, newest first.".to_string(),
            parameters_json: schema(json!({"path": path_prop(), "max": {"type": "integer"}}), &[]),
        },
        ToolSpec {
            name: "dir_size".to_string(),
            description: "Measures total size of a directory: file count, folder count, bytes.".to_string(),
            parameters_json: schema(json!({"path": path_prop()}), &[]),
        },
        ToolSpec {
            name: "diff_files".to_string(),
            description: "Shows the line difference between two text files (- removed, + added).".to_string(),
            parameters_json: schema(json!({"path_a": {"type": "string", "description": "First file path"}, "to": to_prop()}), &["path_a", "to"]),
        },
        ToolSpec {
            name: "get_working_dir".to_string(),
            description: "Returns the absolute path of the chat's working directory.".to_string(),
            parameters_json: schema(json!({}), &[]),
        },
        ToolSpec {
            name: "context_info".to_string(),
            description: "Returns the context window: total size, tokens used so far, free tokens and percent used.".to_string(),
            parameters_json: schema(json!({}), &[]),
        },
        ToolSpec {
            name: "list_skills".to_string(),
            description: "Lists the registered skills (exact name, description, folder). Call this before guessing a skill name.".to_string(),
            parameters_json: schema(json!({}), &[]),
        },
        ToolSpec {
            name: "list_skill_refs".to_string(),
            description: "Lists a skill's markdown files (SKILL.md and references) given its exact skill name.".to_string(),
            parameters_json: schema(json!({"skill": {"type": "string", "description": "Exact skill name from list_skills"}}), &["skill"]),
        },
        ToolSpec {
            name: "read_skill_ref".to_string(),
            description: "Reads a skill file (defaults to SKILL.md when file is omitted), whole or a line range.".to_string(),
            parameters_json: schema(skill_file_props, &["skill"]),
        },
        ToolSpec {
            name: "run_command".to_string(),
            description: "Runs a shell command inside the working directory; always asks the user for approval first.".to_string(),
            parameters_json: schema(json!({"command": {"type": "string", "description": "Shell command to run"}}), &["command"]),
        },
        ToolSpec {
            name: "todo_write".to_string(),
            description: "Publishes the task checklist for the current work: an array of {content, status} items (status: pending or done).".to_string(),
            parameters_json: schema(json!({"tasks": {"type": "array", "items": {"type": "object", "properties": {"content": {"type": "string"}, "status": {"type": "string", "enum": ["pending", "done"]}}, "required": ["content", "status"]}}}), &["tasks"]),
        },
    ]
}

/// Executes one tool call. `working_dir` bounds every path; without it the
/// current directory bounds them.
pub fn execute_tool(
    name: &str,
    arguments_json: &str,
    working_dir: Option<&str>,
) -> Result<String, String> {
    execute_tool_with_roots(name, arguments_json, working_dir, &[])
}

/// Like `execute_tool`, but paths may also live inside `extra_roots`
/// (e.g. registered skill folders), read-only in addition to the working
/// directory.
pub fn execute_tool_with_roots(
    name: &str,
    arguments_json: &str,
    working_dir: Option<&str>,
    extra_roots: &[PathBuf],
) -> Result<String, String> {
    let raw_args = if arguments_json.trim().is_empty() {
        "{}"
    } else {
        arguments_json
    };
    let args: serde_json::Value =
        serde_json::from_str(raw_args).map_err(|error| format!("bad arguments: {error}"))?;
    let roots = resolve_roots(working_dir, extra_roots)?;
    let arg_str = |key: &str| -> String {
        args.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let arg_u64 = |key: &str, default: u64| -> u64 {
        args.get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(default)
    };
    let arg_bool = |key: &str, default: bool| -> bool {
        args.get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(default)
    };
    let arg_usize = |key: &str, default: usize, cap: usize| -> usize {
        let fallback = u64::try_from(default).unwrap_or(u64::MAX);
        usize::try_from(arg_u64(key, fallback))
            .unwrap_or(default)
            .min(cap)
    };
    let arg_path = |key: &str| -> Result<PathBuf, String> { resolve_inside(&roots, &arg_str(key)) };
    match name {
        "list_files" => fs::list_files(&arg_path("path")?, arg_bool("recursive", false)),
        "read_file" => fs::read_file(&arg_path("path")?),
        "read_lines" => fs::read_lines(
            &arg_path("path")?,
            arg_u64("start_line", 1).max(1),
            arg_u64("end_line", u64::MAX),
        ),
        "head_file" => fs::head_file(&arg_path("path")?, arg_usize("n", 20, 500)),
        "tail_file" => fs::tail_file(&arg_path("path")?, arg_usize("n", 20, 500)),
        "count_lines" => fs::count_lines(&arg_path("path")?),
        "file_info" => fs::file_info(&arg_path("path")?),
        "file_exists" => Ok(fs::file_exists(&arg_path("path")?)),
        "write_file" => fs::write_file(&arg_path("path")?, &arg_str("content")),
        "append_file" => fs::append_file(&arg_path("path")?, &arg_str("content")),
        "edit_file" => fs::edit_file(
            &arg_path("path")?,
            &arg_str("old_text"),
            &arg_str("new_text"),
            arg_bool("all", false),
        ),
        "create_dir" => fs::create_dir(&arg_path("path")?),
        "delete_file" => fs::delete_file(&arg_path("path")?),
        "move_file" => fs::move_file(&arg_path("path")?, &arg_path("to")?),
        "copy_file" => fs::copy_file(&arg_path("path")?, &arg_path("to")?),
        "find_files" => search::find_files(&roots[0], &arg_path("path")?, &arg_str("pattern")),
        "search_in_files" => search::search_in_files(
            &roots[0],
            &arg_path("path")?,
            &arg_str("query"),
            args.get("extension").and_then(serde_json::Value::as_str),
            arg_usize("max_results", 50, 200),
        ),
        "dir_tree" => fs::dir_tree(&arg_path("path")?, arg_usize("max_depth", 4, 8)),
        "list_recent" => fs::list_recent(&arg_path("path")?, arg_usize("max", 20, 100)),
        "dir_size" => fs::dir_size(&arg_path("path")?),
        "diff_files" => search::diff_files(&arg_path("path_a")?, &arg_path("to")?),
        "get_working_dir" => Ok(roots[0].display().to_string()),
        "run_command" => {
            let command = arg_str("command");
            if command.trim().is_empty() {
                return Err("command must not be empty".to_string());
            }
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&command)
                .current_dir(&roots[0])
                .output()
                .map_err(|error| error.to_string())?;
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            if !output.stderr.is_empty() {
                text.push_str("\n[stderr]\n");
                text.push_str(&String::from_utf8_lossy(&output.stderr));
            }
            let code = output
                .status
                .code()
                .map(|code| code.to_string())
                .unwrap_or_else(|| "signal".to_string());
            text.push_str(&format!("\n[exit {code}]"));
            Ok(text)
        }
        // The agent loop intercepts todo_write before dispatching here; the
        // arm exists so a direct call still answers instead of erroring.
        "todo_write" => Ok("ok".to_string()),
        other => Err(format!("unknown tool: {other}")),
    }
}

/// Canonical roots every path is resolved against: the working directory
/// plus any extra read-only roots.
fn resolve_roots(
    working_dir: Option<&str>,
    extra_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let primary = match working_dir {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    std::fs::create_dir_all(&primary).map_err(|error| error.to_string())?;
    let mut roots = vec![primary.canonicalize().map_err(|error| error.to_string())?];
    for extra in extra_roots {
        if let Ok(canonical) = extra.canonicalize() {
            roots.push(canonical);
        }
    }
    Ok(roots)
}

/// Resolves `user_path` strictly inside one of `roots` (blocks `..` escapes
/// out of every root).
fn resolve_inside(roots: &[PathBuf], user_path: &str) -> Result<PathBuf, String> {
    let base = &roots[0];
    let joined = if user_path.is_empty() {
        base.to_path_buf()
    } else {
        let candidate = Path::new(user_path);
        if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            base.join(candidate)
        }
    };
    let normalized = normalize(&joined);
    let canonical = normalized
        .canonicalize()
        .unwrap_or_else(|_| normalize(&joined));
    let inside_any = roots
        .iter()
        .any(|root| canonical == *root || canonical.starts_with(root));
    if !inside_any {
        return Err(format!("path escapes the working directory: {user_path}"));
    }
    Ok(normalized)
}

/// Read-only tools inspect the working directory without changing it, so
/// the agent loop runs them without asking; every other tool needs the
/// user's approval (the approvals dock above the composer).
pub fn is_read_only(name: &str) -> bool {
    matches!(
        name,
        "list_files"
            | "read_file"
            | "read_lines"
            | "head_file"
            | "tail_file"
            | "count_lines"
            | "file_info"
            | "file_exists"
            | "find_files"
            | "search_in_files"
            | "dir_tree"
            | "list_recent"
            | "dir_size"
            | "diff_files"
            | "get_working_dir"
            | "context_info"
            | "list_skills"
            | "list_skill_refs"
            | "read_skill_ref"
            | "todo_write"
    )
}

/// Prunes oversized tool results for model history (Strata tool-result-pruner:
/// threshold 8192 chars, head 4096 chars + omission marker + tail 1024 chars).
pub fn prune_tool_output(output: &str) -> String {
    const THRESHOLD_CHARS: usize = 8192;
    const HEAD_CHARS: usize = 4096;
    const TAIL_CHARS: usize = 1024;
    let total_chars = output.chars().count();
    if total_chars <= THRESHOLD_CHARS {
        return output.to_string();
    }
    let omitted = total_chars.saturating_sub(HEAD_CHARS.saturating_add(TAIL_CHARS));
    let head: String = output.chars().take(HEAD_CHARS).collect();
    let tail: String = output
        .chars()
        .skip(HEAD_CHARS.saturating_add(omitted))
        .collect();
    format!("{head}\n\n[... {omitted} chars omitted from middle of tool result ...]\n\n{tail}")
}

/// A one-line human summary of what a call touched — the file path for file
/// tools, the command for `run_command`, the skill for skill tools — for
/// the chat's tool-execution tree. Empty when the tool has no meaningful
/// target.
pub fn describe_call(name: &str, arguments_json: &str) -> String {
    let Ok(args) = serde_json::from_str::<serde_json::Value>(arguments_json) else {
        return String::new();
    };
    let target = match name {
        "run_command" => args.get("command").and_then(serde_json::Value::as_str),
        "list_skill_refs" | "read_skill_ref" => {
            args.get("skill").and_then(serde_json::Value::as_str)
        }
        _ => args.get("path").and_then(serde_json::Value::as_str),
    };
    target
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| {
            // One line, capped — the tree row is a single execution line.
            let flat: String = text.chars().filter(|c| *c != '\n').collect();
            flat.chars().take(64).collect()
        })
        .unwrap_or_default()
}

/// A registered skill as the skill tools see it: display name, one-line
/// description, absolute folder (SKILL.md lives directly inside).
#[derive(Debug, Clone)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub folder: PathBuf,
}

/// True for the skill-registry tools — they read the registered skill
/// folders, not the working directory, so they run without approval like
/// the other read-only tools.
pub fn is_skill_tool(name: &str) -> bool {
    matches!(name, "list_skills" | "list_skill_refs" | "read_skill_ref")
}

/// Executes one skill-registry tool against `skills` (from `list_skills`
/// down). Kept separate from `execute_tool_with_roots`: the fs tools only
/// know the skill folders as anonymous extra roots, while these need the
/// names and descriptions.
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
    let args: serde_json::Value =
        serde_json::from_str(raw_args).map_err(|error| format!("bad arguments: {error}"))?;
    let arg_str = |key: &str| -> String {
        args.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let find = |needle: &str| -> Option<&SkillEntry> {
        let needle = needle.trim();
        skills.iter().find(|skill| {
            skill.name.eq_ignore_ascii_case(needle) || skill.folder.as_path() == Path::new(needle)
        })
    };
    // Naming the available skills in a refusal stops the guess-the-name
    // loop: without it the model hallucinates skill names round after
    // round until the agent round cap kills the reply (seen in the event
    // log: read_skill_ref rust-rosetta-stone / go-tui / rustrover ...).
    let unknown_skill = |needle: String| -> String {
        let names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
        if names.is_empty() {
            format!("unknown skill: {needle} (no skills registered)")
        } else {
            format!("unknown skill: {needle}. Available: {}", names.join(", "))
        }
    };
    match name {
        "list_skills" => {
            if skills.is_empty() {
                return Ok("No skills registered.".to_string());
            }
            Ok(skills
                .iter()
                .map(|skill| {
                    format!(
                        "{} — {} [{}]",
                        skill.name,
                        skill.description,
                        skill.folder.display()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "list_skill_refs" => {
            let skill = find(&arg_str("skill")).ok_or_else(|| unknown_skill(arg_str("skill")))?;
            let mut files: Vec<String> = Vec::new();
            collect_markdown(&skill.folder, 0, &mut files)?;
            if files.is_empty() {
                Ok(format!("{} has no skill files", skill.name))
            } else {
                Ok(files.join("\n"))
            }
        }
        "read_skill_ref" => {
            let skill = find(&arg_str("skill")).ok_or_else(|| unknown_skill(arg_str("skill")))?;
            let relative_raw = arg_str("file");
            let relative = if relative_raw.trim().is_empty() {
                "SKILL.md".to_string()
            } else {
                relative_raw
            };
            let joined = normalize(&skill.folder.join(&relative));
            let canonical = joined.canonicalize().unwrap_or_else(|_| normalize(&joined));
            let root = skill
                .folder
                .canonicalize()
                .unwrap_or_else(|_| normalize(&skill.folder));
            if canonical != root && !canonical.starts_with(&root) {
                return Err(format!("file escapes the skill folder: {relative}"));
            }
            let start = args
                .get("start_line")
                .and_then(serde_json::Value::as_u64)
                .map(|line| line.max(1));
            match start {
                None => fs::read_file(&joined),
                Some(start) => {
                    let end = args
                        .get("end_line")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(u64::MAX);
                    fs::read_lines(&joined, start, end)
                }
            }
        }
        _ => Err(format!("unknown skill tool: {name}")),
    }
}

/// Lists SKILL.md plus every Markdown file under it (references live in
/// subfolders like `references/`), relative to the skill folder.
fn collect_markdown(dir: &Path, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
    if depth > 3 {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.starts_with('.') {
                collect_markdown(&path, depth.saturating_add(1), out)?;
            }
        } else if name.ends_with(".md") {
            out.push(path.to_string_lossy().into_owned());
        }
    }
    out.sort();
    Ok(())
}

/// Lexically normalizes `.` and `..` without touching the filesystem.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        // Unique dir per test: tests run in parallel within one process and
        // a shared dir lets one test's cleanup delete another's fixture.
        let dir = std::env::temp_dir().join(format!("chat-tools-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("nested path")).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn write_read_and_list_round_trip() {
        let root = root("roundtrip");
        execute_tool(
            "write_file",
            r#"{"path":"notes/today.md","content":"hello"}"#,
            Some(root.to_str().unwrap()),
        )
        .unwrap();
        let content = execute_tool(
            "read_file",
            r#"{"path":"notes/today.md"}"#,
            Some(root.to_str().unwrap()),
        )
        .unwrap();
        assert_eq!(content, "hello");
        let listing =
            execute_tool("list_files", r#"{"path":""}"#, Some(root.to_str().unwrap())).unwrap();
        assert!(listing.contains("notes/"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn path_escape_is_refused() {
        let root = root("escape");
        let result = execute_tool(
            "read_file",
            r#"{"path":"../../etc/passwd"}"#,
            Some(root.to_str().unwrap()),
        );
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn move_and_delete() {
        let root = root("movedelete");
        let root_str = root.to_str().unwrap().to_string();
        execute_tool(
            "write_file",
            r#"{"path":"a.txt","content":"x"}"#,
            Some(&root_str),
        )
        .unwrap();
        execute_tool(
            "move_file",
            r#"{"path":"a.txt","to":"b.txt"}"#,
            Some(&root_str),
        )
        .unwrap();
        assert!(root.join("b.txt").exists());
        execute_tool("delete_file", r#"{"path":"b.txt"}"#, Some(&root_str)).unwrap();
        assert!(!root.join("b.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_edit_and_search_work_together() {
        let root = root("copyeditsearch");
        let root_str = root.to_str().unwrap().to_string();
        write(
            &root,
            "src/lib.rs",
            "fn main() {\n    println!(\"hi\");\n}\n",
        );
        execute_tool(
            "copy_file",
            r#"{"path":"src/lib.rs","to":"src/copy.rs"}"#,
            Some(&root_str),
        )
        .unwrap();
        assert!(root.join("src/copy.rs").exists());
        execute_tool(
            "edit_file",
            r#"{"path":"src/copy.rs","old_text":"println!(\"hi\")","new_text":"println!(\"bye\")"}"#,
            Some(&root_str),
        )
        .unwrap();
        // Second identical edit must refuse (now more than one... zero here).
        let again = execute_tool(
            "edit_file",
            r#"{"path":"src/copy.rs","old_text":"println!(\"hi\")","new_text":"x"}"#,
            Some(&root_str),
        );
        assert!(again.is_err());
        let hits = execute_tool(
            "search_in_files",
            r#"{"path":"","query":"bye","extension":"rs"}"#,
            Some(&root_str),
        )
        .unwrap();
        assert!(hits.contains("copy.rs:2"), "hits: {hits}");
        let diff = execute_tool(
            "diff_files",
            r#"{"path_a":"src/lib.rs","to":"src/copy.rs"}"#,
            Some(&root_str),
        )
        .unwrap();
        assert!(diff.contains("-     println!(\"hi\");"), "diff: {diff}");
        assert!(diff.contains("+     println!(\"bye\");"), "diff: {diff}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn line_ranges_and_recent_listing() {
        let root = root("linerecent");
        let root_str = root.to_str().unwrap().to_string();
        write(&root, "notes/one.txt", "a\nb\nc\nd\ne\n");
        let slice = execute_tool(
            "read_lines",
            r#"{"path":"notes/one.txt","start_line":2,"end_line":3}"#,
            Some(&root_str),
        )
        .unwrap();
        assert_eq!(slice, "2: b\n3: c");
        let head = execute_tool(
            "head_file",
            r#"{"path":"notes/one.txt","n":2}"#,
            Some(&root_str),
        )
        .unwrap();
        assert_eq!(head, "a\nb");
        let tail = execute_tool(
            "tail_file",
            r#"{"path":"notes/one.txt","n":2}"#,
            Some(&root_str),
        )
        .unwrap();
        assert_eq!(tail, "d\ne");
        let count = execute_tool(
            "count_lines",
            r#"{"path":"notes/one.txt"}"#,
            Some(&root_str),
        )
        .unwrap();
        assert_eq!(count, "5");
        let recent =
            execute_tool("list_recent", r#"{"path":"","max":5}"#, Some(&root_str)).unwrap();
        assert!(recent.contains("one.txt"), "recent: {recent}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn structure_and_existence_tools() {
        let root = root("structure");
        let root_str = root.to_str().unwrap().to_string();
        write(&root, "sub/file.txt", "x");
        let exists =
            execute_tool("file_exists", r#"{"path":"sub/file.txt"}"#, Some(&root_str)).unwrap();
        assert_eq!(exists, "file");
        let missing =
            execute_tool("file_exists", r#"{"path":"nope.txt"}"#, Some(&root_str)).unwrap();
        assert_eq!(missing, "missing");
        let tree = execute_tool("dir_tree", r#"{"path":""}"#, Some(&root_str)).unwrap();
        assert!(tree.contains("sub/"), "tree: {tree}");
        assert!(tree.contains("file.txt"), "tree: {tree}");
        let size = execute_tool("dir_size", r#"{"path":""}"#, Some(&root_str)).unwrap();
        assert!(size.contains("files: 1"), "size: {size}");
        let found = execute_tool(
            "find_files",
            r#"{"path":"","pattern":"file"}"#,
            Some(&root_str),
        )
        .unwrap();
        assert!(found.contains("file.txt"), "found: {found}");
        let info =
            execute_tool("file_info", r#"{"path":"sub/file.txt"}"#, Some(&root_str)).unwrap();
        assert!(info.contains("type: file"), "info: {info}");
        let pwd = execute_tool("get_working_dir", r#"{}"#, Some(&root_str)).unwrap();
        assert_eq!(pwd, root.canonicalize().unwrap().display().to_string());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn extra_roots_are_readable_but_not_escapable() {
        let work = root("extraroots-work");
        let extra = root("extraroots-extra");
        std::fs::write(extra.join("SKILL.md"), "# skill\nbody\n").unwrap();
        let work_str = work.to_str().unwrap().to_string();
        // Absolute path into the extra root works (the skills note hands
        // the model absolute SKILL.md paths).
        let abs = format!("{{\"path\":\"{}\"}}", extra.join("SKILL.md").display());
        let by_abs = execute_tool_with_roots(
            "read_file",
            &abs,
            Some(&work_str),
            std::slice::from_ref(&extra),
        )
        .unwrap();
        assert!(by_abs.contains("body"), "by_abs: {by_abs}");
        // Without the extra root the same read is refused.
        assert!(execute_tool("read_file", r#"{"path":"SKILL.md"}"#, Some(&work_str)).is_err());
        // Escaping every root is still refused.
        assert!(execute_tool_with_roots(
            "read_file",
            r#"{"path":"../../etc/passwd"}"#,
            Some(&work_str),
            &[extra],
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn run_command_executes_inside_working_dir() {
        let root = root("runcmd");
        let root_str = root.to_str().unwrap().to_string();
        execute_tool(
            "write_file",
            r#"{"path":"a.txt","content":"hi"}"#,
            Some(&root_str),
        )
        .unwrap();
        let output =
            execute_tool("run_command", r#"{"command":"cat a.txt"}"#, Some(&root_str)).unwrap();
        assert!(output.contains("hi"), "output: {output}");
        assert!(output.contains("[exit 0]"), "output: {output}");
        let refused = execute_tool("run_command", r#"{"command":""}"#, Some(&root_str));
        assert!(refused.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_only_classification_matches_specs() {
        let write_tools = [
            "write_file",
            "append_file",
            "edit_file",
            "create_dir",
            "delete_file",
            "move_file",
            "copy_file",
            "run_command",
        ];
        for spec in tool_specs() {
            let write_tool = write_tools.contains(&spec.name.as_str());
            assert_ne!(
                is_read_only(&spec.name),
                write_tool,
                "tool {} must be exactly one of read-only / write",
                spec.name
            );
        }
        assert!(is_read_only("read_file"));
        assert!(is_read_only("todo_write"));
        assert!(!is_read_only("write_file"));
        assert!(!is_read_only("run_command"));
    }

    #[test]
    fn test_tool_specs_declare_explicit_required_arrays() {
        let specs = tool_specs();
        assert_eq!(specs.len(), 28, "all 28 tools remain registered");
        let by_name = |name: &str| {
            specs
                .iter()
                .find(|t| t.name == name)
                .unwrap_or_else(|| panic!("missing tool {name}"))
        };
        for spec in &specs {
            let schema: serde_json::Value =
                serde_json::from_str(&spec.parameters_json).expect("schema JSON");
            assert_eq!(schema["type"], "object", "schema type for {}", spec.name);
            assert!(
                schema["properties"].is_object(),
                "properties object for {}",
                spec.name
            );
            assert!(
                schema["required"].is_array(),
                "required array for {}",
                spec.name
            );
        }
        for (tool, keys) in [
            ("read_file", &["path"][..]),
            ("write_file", &["path", "content"][..]),
            ("edit_file", &["path", "old_text", "new_text"][..]),
            ("move_file", &["path", "to"][..]),
            ("run_command", &["command"][..]),
            ("todo_write", &["tasks"][..]),
            ("list_skill_refs", &["skill"][..]),
            ("read_skill_ref", &["skill"][..]),
            ("diff_files", &["path_a", "to"][..]),
        ] {
            let schema: serde_json::Value =
                serde_json::from_str(&by_name(tool).parameters_json).expect("schema");
            let req = schema["required"].as_array().expect("required array");
            for key in keys {
                assert!(
                    req.iter().any(|v| v.as_str() == Some(key)),
                    "{tool} required must contain {key}: {req:?}"
                );
            }
        }
        let rs_schema: serde_json::Value =
            serde_json::from_str(&by_name("read_skill_ref").parameters_json).expect("rs schema");
        let rs_req = rs_schema["required"].as_array().expect("rs required");
        assert!(
            !rs_req.iter().any(|v| v.as_str() == Some("file")),
            "file optional (defaults SKILL.md)"
        );
        let cwd_schema: serde_json::Value =
            serde_json::from_str(&by_name("get_working_dir").parameters_json).expect("cwd schema");
        assert_eq!(cwd_schema["required"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn test_prune_tool_output_bounds_long_unicode_outputs() {
        let small = "x".repeat(8192);
        assert_eq!(prune_tool_output(&small), small);

        let mut long = String::from("HEAD-");
        for i in 0..10_000 {
            long.push(if i % 2 == 0 { 'я' } else { 'a' });
        }
        long.push_str("-TAIL");
        let pruned = prune_tool_output(&long);
        assert!(
            pruned.chars().count() < 8192,
            "pruned must be under threshold: {}",
            pruned.chars().count()
        );
        assert!(pruned.starts_with("HEAD-"));
        assert!(pruned.ends_with("-TAIL"));
        assert!(
            pruned.contains("omitted"),
            "marker names omission: {pruned}"
        );
    }

    #[test]
    fn test_read_skill_ref_defaults_missing_file_to_skill_md_and_blank_args_work() {
        let dir = root("skill-default-file");
        let skill = dir.join("demo-skill");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "# Demo skill body\n").unwrap();
        let skills = vec![SkillEntry {
            name: "demo".to_string(),
            description: "Demo".to_string(),
            folder: skill,
        }];
        let read = execute_skill_tool("read_skill_ref", r#"{"skill":"demo"}"#, &skills)
            .expect("missing file defaults to SKILL.md");
        assert!(read.contains("Demo skill body"), "{read}");

        let empty_args =
            execute_tool("list_files", "", dir.to_str()).expect("blank args treated as {}");
        assert!(empty_args.contains("demo-skill"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn describe_call_names_the_target() {
        assert_eq!(
            describe_call("read_file", r#"{"path":"src/main.rs"}"#),
            "src/main.rs"
        );
        assert_eq!(
            describe_call("run_command", r#"{"command":"cargo build"}"#),
            "cargo build"
        );
        assert_eq!(
            describe_call("read_skill_ref", r#"{"skill":"rust-dev","file":"a.md"}"#),
            "rust-dev"
        );
        // Unknown tool / bad JSON / missing key → no target line.
        assert_eq!(describe_call("todo_write", r#"{"tasks":[]}"#), "");
        assert_eq!(describe_call("read_file", "not json"), "");
        assert_eq!(describe_call("read_file", r#"{"path":"  "}"#), "");
        // Newlines flatten and the row cap applies.
        let long = describe_call("read_file", &format!(r#"{{"path":"{}"}}"#, "x".repeat(100)));
        assert_eq!(long.chars().count(), 64);
    }

    #[test]
    fn skill_tools_list_and_read() {
        let dir = root("skilltools");
        let skill = dir.join("rust-dev");
        std::fs::create_dir_all(skill.join("references")).unwrap();
        std::fs::write(skill.join("SKILL.md"), "# rust\n").unwrap();
        std::fs::write(skill.join("references/tdd.md"), "red\ngreen\nrefactor\n").unwrap();
        let skills = vec![SkillEntry {
            name: "rust-dev".to_string(),
            description: "Rust work".to_string(),
            folder: skill.clone(),
        }];
        let listed = execute_skill_tool("list_skills", "{}", &skills).unwrap();
        assert!(listed.contains("rust-dev — Rust work"), "{listed}");
        let refs =
            execute_skill_tool("list_skill_refs", r#"{"skill":"rust-dev"}"#, &skills).unwrap();
        assert!(refs.contains("SKILL.md"), "{refs}");
        assert!(refs.contains("references/tdd.md"), "{refs}");
        // Whole read and ranged read.
        let whole = execute_skill_tool(
            "read_skill_ref",
            r#"{"skill":"rust-dev","file":"references/tdd.md"}"#,
            &skills,
        )
        .unwrap();
        assert!(whole.contains("refactor"), "{whole}");
        let ranged = execute_skill_tool(
            "read_skill_ref",
            r#"{"skill":"rust-dev","file":"references/tdd.md","start_line":2,"end_line":2}"#,
            &skills,
        )
        .unwrap();
        assert_eq!(ranged, "2: green");
        // Unknown skill and escape attempts refuse; the refusal names the
        // available skills so the model stops guessing names.
        let unknown = execute_skill_tool("list_skill_refs", r#"{"skill":"nope"}"#, &skills)
            .expect_err("unknown skill must refuse");
        assert!(unknown.contains("rust-dev"), "{unknown}");
        assert!(execute_skill_tool(
            "read_skill_ref",
            r#"{"skill":"rust-dev","file":"../outside.md"}"#,
            &skills
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

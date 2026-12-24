//! Chat tools: faithful Rust analog of `@deepseek-ai/dsh-*` tool contracts scoped
//! to the chat's working directory (plus read-only skill folders as `extra_roots`).
//! Write/edit/bash stay confined to the primary working directory.

mod bash_op;
mod contracts;
mod fs_ops;
mod rg_runner;
mod sandbox;
pub(crate) mod schema_json;
mod search_ops;
mod skill_ops;
mod xml_call;

#[cfg(test)]
mod dsh_action_tests;
#[cfg(test)]
mod dsh_fs_tests;
#[cfg(test)]
mod dsh_schema_tests;
#[cfg(test)]
mod skill_search_tests;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use serde_json::Value;
use tessari_chat_core::engines::ToolSpec;

pub use skill_ops::{discover_skill_entries, execute_skill_tool_searching, SkillEntry};
pub use xml_call::extract_tool_calls;

pub use contracts::DSH_TOOL_SECTIONS;

/// Every dsh-compatible tool offered to the model (8 dsh tools + `read_skill_ref`).
pub fn tool_specs() -> Vec<ToolSpec> {
    contracts::core_tool_specs()
}

/// Executes one workspace tool call inside `working_dir` (or current dir).
pub fn execute_tool(
    name: &str,
    arguments_json: &str,
    working_dir: Option<&str>,
) -> Result<String, String> {
    execute_tool_with_roots(name, arguments_json, working_dir, &[])
}

/// Like `execute_tool`, with `extra_roots` readable for read-only file/search tools;
/// `write`, `edit` and `bash` `workdir` never write outside `working_dir`.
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
    let args: Value =
        serde_json::from_str(raw_args).map_err(|error| format!("bad arguments: {error}"))?;
    let roots = resolve_roots(working_dir, extra_roots)?;
    match name {
        "read" => {
            let p = resolve_inside(&roots, file_path_arg(&args)?)?;
            fs_ops::read(&p, &args)
        }
        "write" => {
            let p = resolve_write_inside(&roots, file_path_arg(&args)?)?;
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| "content must be a string".to_string())?;
            fs_ops::write(&p, content)
        }
        "edit" => {
            // Validate argument constraints before touching disk paths.
            let raw_path = file_path_arg(&args)?;
            let old_string = args
                .get("old_string")
                .and_then(Value::as_str)
                .ok_or_else(|| "old_string must be a non-empty string".to_string())?;
            if old_string.is_empty() {
                return Err("old_string must be a non-empty string".to_string());
            }
            let new_string = args
                .get("new_string")
                .and_then(Value::as_str)
                .ok_or_else(|| "new_string must be a string".to_string())?;
            if old_string == new_string {
                return Err("old_string and new_string must differ".to_string());
            }
            let replace_all = args
                .get("replace_all")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let p = resolve_write_inside(&roots, raw_path)?;
            fs_ops::edit(&p, old_string, new_string, replace_all)
        }
        "glob" => search_ops::glob(&args, &roots),
        "grep" => search_ops::grep(&args, &roots),
        "bash" | "shell" => {
            let description = args
                .get("description")
                .and_then(Value::as_str)
                .ok_or_else(|| "description must be a string".to_string())?;
            let _ = description;
            let command = args
                .get("command")
                .and_then(Value::as_str)
                .ok_or_else(|| "command must be a non-empty string".to_string())?;
            let base = roots
                .first()
                .ok_or_else(|| "no working directory".to_string())?;
            let workdir = match args.get("workdir").and_then(Value::as_str) {
                None => base.clone(),
                Some(w) if w.trim().is_empty() => base.clone(),
                Some(w) => resolve_write_inside(&roots, w)?,
            };
            let timeout_ms = match args.get("timeoutMs") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_u64() {
                    Some(n) if n >= 1 => Some(n),
                    _ => return Err("timeoutMs must be a positive integer".to_string()),
                },
            };
            bash_op::run(command, &workdir, timeout_ms)
        }
        "todo_write" => skill_ops::execute_todo_write(arguments_json),
        "skill" | "read_skill_ref" => Err(format!(
            "{name} requires skill registry context (execute_skill_tool)"
        )),
        other => Err(format!("unknown tool: {other}")),
    }
}

fn file_path_arg(args: &Value) -> Result<&str, String> {
    let raw = args
        .get("file_path")
        .and_then(Value::as_str)
        .ok_or_else(|| "file_path must be a non-empty string".to_string())?;
    if raw.trim().is_empty() {
        return Err("file_path must be a non-empty string".to_string());
    }
    Ok(raw)
}

pub(crate) use sandbox::{resolve_inside, resolve_roots, resolve_write_inside};

/// Read-only tools never modify files or run commands (approval-free and ReadOnly-mode safe).
pub fn is_read_only(name: &str) -> bool {
    matches!(
        name,
        "glob" | "grep" | "read" | "skill" | "todo_write" | "read_skill_ref"
    )
}

/// Prunes oversized tool results for model history (Strata 8192/4096/1024 budgets).
pub fn prune_tool_output(output: &str) -> String {
    prune_chars(output, 8192, 4096, 1024)
}

/// Tool-aware pruning: loaded skill instructions must reach the model whole (they
/// are the instructions themselves, pruned later only by context compaction), so
/// skill results use a 96,000-char ceiling; ordinary tool output keeps 8192.
pub fn prune_tool_output_for(name: &str, output: &str) -> String {
    if is_skill_tool(name) {
        prune_chars(output, 96_000, 64_000, 24_000)
    } else {
        prune_tool_output(output)
    }
}

fn prune_chars(output: &str, threshold: usize, head: usize, tail: usize) -> String {
    let total_chars = output.chars().count();
    if total_chars <= threshold {
        return output.to_string();
    }
    let omitted = total_chars.saturating_sub(head.saturating_add(tail));
    let head_str: String = output.chars().take(head).collect();
    let tail_str: String = output.chars().skip(head.saturating_add(omitted)).collect();
    format!(
        "{head_str}\n\n[... {omitted} chars omitted from middle of tool result ...]\n\n{tail_str}"
    )
}

/// A one-line human summary of what a call touched (target path, command description, pattern, skill name).
pub fn describe_call(name: &str, arguments_json: &str) -> String {
    let Ok(args) = serde_json::from_str::<Value>(arguments_json) else {
        return String::new();
    };
    let get_str = |key: &str| args.get(key).and_then(Value::as_str);
    let target = match name {
        "bash" => get_str("description").or_else(|| get_str("command")),
        "shell" => get_str("description").or_else(|| get_str("command")),
        "read" | "write" | "edit" => get_str("file_path"),
        "glob" | "grep" => get_str("pattern").or_else(|| get_str("path")),
        "skill" => get_str("name"),
        "read_skill_ref" => get_str("skill"),
        _ => None,
    };
    target
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| {
            let flat: String = text.chars().filter(|c| *c != '\n').collect();
            flat.chars().take(64).collect()
        })
        .unwrap_or_default()
}

/// True for skill-registry tools (`skill`, `read_skill_ref`), dispatched with `SkillEntry` list.
pub fn is_skill_tool(name: &str) -> bool {
    matches!(name, "skill" | "read_skill_ref")
}

/// Executes `todo_write` returning dsh summary text (used by the agent loop branch).
pub fn execute_todo_write_or_summary(arguments_json: &str) -> Result<String, String> {
    skill_ops::execute_todo_write(arguments_json)
}

/// Executes a skill-registry tool (`skill` or `read_skill_ref`).
pub fn execute_skill_tool(
    name: &str,
    arguments_json: &str,
    skills: &[SkillEntry],
) -> Result<String, String> {
    skill_ops::execute_skill_tool(name, arguments_json, skills)
}

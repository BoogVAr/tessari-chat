//! dsh `present` and `working_directory` tool contracts.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tessari_chat_core::engines::ToolSpec;

use super::args_validate::validate_tool_args;

const MAX_PRESENT_FILES: usize = 8;

fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

fn present_schema_string() -> String {
    let path_prop = serde_json::to_string(&json!({
        "type": "string",
        "description": "Path of an existing regular file. Relative paths use the Session working directory."
    }))
    .unwrap_or_else(|_| "{}".to_string());
    let desc_prop = serde_json::to_string(&json!({
        "type": "string",
        "description": "Brief description for the user."
    }))
    .unwrap_or_else(|_| "{}".to_string());
    let items = format!(
        "{{\"type\":\"object\",\"additionalProperties\":false,\"properties\":{{\"path\":{path_prop},\"description\":{desc_prop}}},\"required\":[\"path\"]}}"
    );
    let files_prop = format!(
        "{{\"type\":\"array\",\"description\":{},\"items\":{items}}}",
        json_str("Usually the 1-2 most important deliverables; at most 4 per call.")
    );
    super::contracts::schema(&[("files", files_prop)], &["files"])
}

pub fn present_tool_specs() -> Vec<ToolSpec> {
    vec![ToolSpec {
        name: "present".to_string(),
        description: "Declare existing files as final deliverables for the user. Use it when the user needs a separate file, especially Office documents, spreadsheets, and slide decks; prefer your final response when that suffices. The user opens the current files; their contents are not copied."
            .to_string(),
        parameters_json: present_schema_string(),
    }]
}

pub fn working_directory_tool_spec() -> ToolSpec {
    let cd_prop = serde_json::to_string(&json!({
        "type": "string",
        "description": "Existing directory to enter. Omit to read the current directory."
    }))
    .unwrap_or_else(|_| "{}".to_string());
    ToolSpec {
        name: "working_directory".to_string(),
        description: "Read the current working directory, or change it with cd. Relative paths use the current directory. Existing shells and running processes keep their own directories."
            .to_string(),
        parameters_json: super::contracts::schema(&[("cd", cd_prop)], &[]),
    }
}

fn canonical_string(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

pub fn execute_present_tool(args: &Value, roots: &[PathBuf]) -> Result<String, String> {
    let schema: Value = serde_json::from_str(&present_schema_string())
        .map_err(|e| format!("internal present schema error: {e}"))?;
    validate_tool_args(&schema, args, &["files"], Some(&["path", "description"]))?;

    let files = args
        .get("files")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if files.is_empty() || files.len() > MAX_PRESENT_FILES {
        return Err(format!("present accepts 1 to {MAX_PRESENT_FILES} files"));
    }
    if roots.is_empty() {
        return Err("present requires a working directory".to_string());
    }
    let mut lines: Vec<String> = Vec::with_capacity(files.len());
    for file in files {
        let raw_path = file.get("path").and_then(Value::as_str).unwrap_or("");
        if raw_path.trim().is_empty() {
            return Err("present requires a non-empty file path".to_string());
        }
        let resolved = super::resolve_inside(roots, raw_path).map_err(|_| {
            format!(
                "Cannot present {raw_path}: file not found. Check the path, create the file if needed, and retry."
            )
        })?;
        match std::fs::symlink_metadata(&resolved) {
            Err(_) => {
                return Err(format!(
                    "Cannot present {raw_path}: file not found. Check the path, create the file if needed, and retry."
                ));
            }
            Ok(meta) if !meta.file_type().is_file() => {
                return Err(format!("Cannot present {raw_path}: not a regular file"));
            }
            Ok(_) => {}
        }
        let canon = canonical_string(&resolved);
        lines.push(format!("Presented {canon}"));
    }
    Ok(lines.join("\n"))
}

pub fn execute_working_directory_tool(args: &Value, roots: &[PathBuf]) -> Result<String, String> {
    let spec = working_directory_tool_spec();
    let schema: Value = serde_json::from_str(&spec.parameters_json)
        .map_err(|e| format!("internal working_directory schema error: {e}"))?;
    validate_tool_args(&schema, args, &["cd"], None)?;

    let base = roots
        .first()
        .ok_or_else(|| "working-directory: default directory missing".to_string())?;
    let current = canonical_string(base);
    match args.get("cd") {
        None | Some(Value::Null) => Ok(current),
        Some(value) => {
            let raw = value.as_str().unwrap_or("");
            if raw.is_empty() {
                return Err("working-directory: cd must not be empty".to_string());
            }
            let target = super::resolve_write_inside(roots, raw)?;
            if !target.is_dir() {
                return Err(format!(
                    "working-directory: directory does not exist: {}",
                    json_str(raw)
                ));
            }
            Ok(canonical_string(&target))
        }
    }
}

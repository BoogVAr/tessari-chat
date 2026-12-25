//! Jupyter notebook cell edits matching upstream Claude Code `NotebookEdit` semantics:
//! `replace` (default) overwrites cell source and clears code cell outputs/execution_count,
//! `insert` adds a cell after `cell_id` (or at notebook start without `cell_id`, `cell_type` required),
//! `delete` removes the target cell. Never executes notebook code or spawns processes.

use std::path::Path;

use serde_json::{json, Value};
use tessari_chat_core::engines::ToolSpec;

use super::args_validate::validate_tool_args;

fn json_key(key: &str) -> String {
    serde_json::to_string(key).unwrap_or_else(|_| "\"\"".to_string())
}

fn prop(value: Value) -> String {
    serde_json::to_string(&value).unwrap_or_else(|_| "null".to_string())
}

fn map_json(entries: &[(&str, String)]) -> String {
    let mut out = String::from("{");
    for (i, (key, value)) in entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&json_key(key));
        out.push(':');
        out.push_str(value);
    }
    out.push('}');
    out
}

fn notebook_edit_schema_string() -> String {
    let props = map_json(&[
        (
            "notebook_path",
            prop(
                json!({"type": "string", "description": "Absolute or workspace-relative path to the Jupyter notebook file."}),
            ),
        ),
        (
            "cell_id",
            prop(
                json!({"type": "string", "description": "Target cell identifier (required for replace and delete; omit on insert to add at the start)."}),
            ),
        ),
        (
            "new_source",
            prop(
                json!({"type": "string", "description": "Replacement or inserted cell source text; pass an empty string for delete."}),
            ),
        ),
        (
            "cell_type",
            prop(
                json!({"type": "string", "enum": ["code", "markdown"], "description": "Type of the new cell, required for insert."}),
            ),
        ),
        (
            "edit_mode",
            prop(
                json!({"type": "string", "enum": ["replace", "insert", "delete"], "default": "replace", "description": "replace overwrites target source (default), insert adds after target or at start, delete removes target."}),
            ),
        ),
    ]);
    format!(
        "{{\"type\":\"object\",\"additionalProperties\":false,\"properties\":{props},\"required\":[\"notebook_path\",\"new_source\"]}}"
    )
}

pub fn notebook_edit_tool_spec() -> ToolSpec {
    ToolSpec {
        name: "NotebookEdit".to_string(),
        description: "Edit cells in a Jupyter notebook (.ipynb). Modes: replace (default) replaces the source of the cell targeted by cell_id and clears saved outputs and execution count on code cells; insert adds a new cell after the target cell_id, or at the start of the notebook when cell_id is omitted, and requires cell_type (code or markdown); delete removes the cell with cell_id. Requires notebook_path and new_source. Refuses non-UTF-8 files and never executes notebook code.".to_string(),
        parameters_json: notebook_edit_schema_string(),
    }
}

fn write_notebook(
    target: &Path,
    mut root: serde_json::Map<String, Value>,
    cells: Vec<Value>,
) -> Result<(), String> {
    root.insert("cells".to_string(), Value::Array(cells));
    let text = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|e| format!("NotebookEdit failed to encode notebook JSON: {e}"))?;
    std::fs::write(target, text)
        .map_err(|e| format!("NotebookEdit failed to write {}: {e}", target.display()))
}

pub fn execute_notebook_edit_tool(args: &Value, target: &Path) -> Result<String, String> {
    let schema: Value = serde_json::from_str(&notebook_edit_schema_string())
        .map_err(|e| format!("internal NotebookEdit schema error: {e}"))?;
    validate_tool_args(
        &schema,
        args,
        &[
            "notebook_path",
            "cell_id",
            "new_source",
            "cell_type",
            "edit_mode",
        ],
        None,
    )?;

    let bytes = std::fs::read(target)
        .map_err(|e| format!("NotebookEdit failed to read {}: {e}", target.display()))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| format!("NotebookEdit notebook must be UTF-8 text: {e}"))?;
    let doc: Value = serde_json::from_str(text)
        .map_err(|e| format!("NotebookEdit notebook is not valid JSON: {e}"))?;
    let root = doc
        .as_object()
        .cloned()
        .ok_or_else(|| "NotebookEdit notebook root must be a JSON object".to_string())?;
    let cells = root
        .get("cells")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| "NotebookEdit notebook must contain a cells array".to_string())?;

    let new_source = args.get("new_source").and_then(Value::as_str).unwrap_or("");
    let mode = args
        .get("edit_mode")
        .and_then(Value::as_str)
        .unwrap_or("replace");
    let cell_id = args
        .get("cell_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let find_pos = |id: &str, list: &[Value]| {
        list.iter()
            .position(|c| c.get("id").and_then(Value::as_str) == Some(id))
    };

    match mode {
        "replace" => {
            let cid =
                cell_id.ok_or_else(|| "NotebookEdit replace mode requires cell_id".to_string())?;
            let pos = find_pos(cid, &cells).ok_or_else(|| {
                format!("NotebookEdit cell_id '{cid}' not found in notebook cells")
            })?;
            let mut updated = cells;
            if let Some(obj) = updated[pos].as_object_mut() {
                obj.insert("source".to_string(), json!(new_source));
                if obj.get("cell_type").and_then(Value::as_str) == Some("code") {
                    obj.insert("execution_count".to_string(), Value::Null);
                    obj.insert("outputs".to_string(), json!([]));
                }
            }
            write_notebook(target, root, updated)?;
            Ok(format!(
                "NotebookEdit replace updated cell {cid} in {}; replaced code cell outputs and execution_count cleared.",
                target.display()
            ))
        }
        "insert" => {
            let ct = args
                .get("cell_type")
                .and_then(Value::as_str)
                .filter(|t| *t == "code" || *t == "markdown")
                .ok_or_else(|| {
                    "NotebookEdit insert mode requires cell_type (code or markdown)".to_string()
                })?;
            let index = match cell_id {
                None => 0,
                Some(cid) => find_pos(cid, &cells).map(|p| p + 1).ok_or_else(|| {
                    format!(
                        "NotebookEdit insert target cell_id '{cid}' not found in notebook cells"
                    )
                })?,
            };
            let mut new_id = uuid::Uuid::new_v4().simple().to_string();
            while find_pos(&new_id, &cells).is_some() {
                new_id = uuid::Uuid::new_v4().simple().to_string();
            }
            let mut cell = json!({
                "cell_type": ct,
                "id": new_id,
                "metadata": {},
                "source": new_source
            });
            if ct == "code" {
                if let Some(obj) = cell.as_object_mut() {
                    obj.insert("execution_count".to_string(), Value::Null);
                    obj.insert("outputs".to_string(), json!([]));
                }
            }
            let mut updated = cells;
            updated.insert(index, cell);
            write_notebook(target, root, updated)?;
            Ok(format!(
                "NotebookEdit insert added {ct} cell {new_id} at index {index} in {}.",
                target.display()
            ))
        }
        "delete" => {
            let cid =
                cell_id.ok_or_else(|| "NotebookEdit delete mode requires cell_id".to_string())?;
            let pos = find_pos(cid, &cells).ok_or_else(|| {
                format!("NotebookEdit cell_id '{cid}' not found in notebook cells")
            })?;
            let mut updated = cells;
            updated.remove(pos);
            write_notebook(target, root, updated)?;
            Ok(format!(
                "NotebookEdit delete removed cell {cid} from {}.",
                target.display()
            ))
        }
        other => Err(format!("NotebookEdit unsupported edit_mode '{other}'")),
    }
}

pub fn execute_notebook_edit_in_roots(
    args: &Value,
    roots: &[std::path::PathBuf],
) -> Result<String, String> {
    let raw = args
        .get("notebook_path")
        .and_then(Value::as_str)
        .ok_or_else(|| "notebook_path must be a string".to_string())?;
    let target = super::sandbox::resolve_write_inside(roots, raw)?;
    execute_notebook_edit_tool(args, &target)
}

pub fn exec_ext(
    name: &str,
    args: &Value,
    roots: &[std::path::PathBuf],
) -> super::ToolSessionOutcome {
    let result = match name {
        "NotebookEdit" => execute_notebook_edit_in_roots(args, roots),
        "ReportFindings" => super::report_findings_op::execute_report_findings_tool(args),
        _ => Err(format!("unknown tool: {name}")),
    };
    super::ToolSessionOutcome::plain(result)
}

pub fn ext_target<'a>(name: &str, args: &'a Value) -> Option<&'a str> {
    match name {
        "NotebookEdit" => args.get("notebook_path").and_then(Value::as_str),
        "ReportFindings" => args
            .get("findings")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|f| {
                f.get("short_summary")
                    .and_then(Value::as_str)
                    .or_else(|| f.get("summary").and_then(Value::as_str))
            }),
        _ => None,
    }
}

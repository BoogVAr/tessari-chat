//! User-requested `draw_table` tool: strict schema, domain bounds, short wire confirmation.
//! Pure validation only - zero filesystem, network or process side effects (read-only).

use serde_json::{json, Value};
use tessari_chat_core::engines::ToolSpec;

use super::args_validate::validate_tool_args;

const MIN_COLUMNS: usize = 1;
const MAX_COLUMNS: usize = 12;
const MIN_ROWS: usize = 1;
const MAX_ROWS: usize = 100;
const MAX_CELL_CHARS: usize = 4000;
const TITLE_CONFIRM_CHARS: usize = 60;

fn draw_table_schema_string() -> String {
    let title = json!({
        "type": "string",
        "description": "Optional short table heading shown above the grid."
    });
    let columns = json!({
        "type": "array",
        "minItems": 1,
        "maxItems": 12,
        "description": "1 to 12 non-blank column labels in display order.",
        "items": { "type": "string", "maxLength": 200 }
    });
    let rows = json!({
        "type": "array",
        "minItems": 1,
        "maxItems": 100,
        "description": "1 to 100 data rows; every row must contain exactly columns.length cells, each a string or a number.",
        "items": {
            "type": "array",
            "items": {
                "oneOf": [
                    { "type": "string" },
                    { "type": "number" }
                ]
            }
        }
    });
    format!(
        "{{\"type\":\"object\",\"additionalProperties\":false,\"properties\":{{\"title\":{},\"columns\":{},\"rows\":{}}},\"required\":[\"columns\",\"rows\"]}}",
        serde_json::to_string(&title).unwrap_or_else(|_| "{}".to_string()),
        serde_json::to_string(&columns).unwrap_or_else(|_| "{}".to_string()),
        serde_json::to_string(&rows).unwrap_or_else(|_| "{}".to_string()),
    )
}

pub fn draw_table_tool_spec() -> ToolSpec {
    ToolSpec {
        name: "draw_table".to_string(),
        description: "Draw a native table card in the chat UI for structured tabular data instead of writing a Markdown pipe table. Supply columns (1-12 non-blank labels), rows (1-100 arrays of string or number cells, each exactly columns.length cells) and optional title. Returns a short confirmation; the user sees the rendered table card directly.".to_string(),
        parameters_json: draw_table_schema_string(),
    }
}

pub fn execute_draw_table_tool(args: &Value) -> Result<String, String> {
    let schema: Value = serde_json::from_str(&draw_table_schema_string())
        .map_err(|e| format!("internal draw_table schema error: {e}"))?;
    validate_tool_args(&schema, args, &["title", "columns", "rows"], None)?;

    let empty_vec = Vec::new();
    let columns = args
        .get("columns")
        .and_then(Value::as_array)
        .unwrap_or(&empty_vec);
    if !(MIN_COLUMNS..=MAX_COLUMNS).contains(&columns.len()) {
        return Err(format!(
            "draw_table columns must have {MIN_COLUMNS} to {MAX_COLUMNS} items (got {})",
            columns.len()
        ));
    }
    for (i, col) in columns.iter().enumerate() {
        let label = col.as_str().unwrap_or("");
        if label.trim().is_empty() {
            return Err(format!("draw_table column {i} label must not be blank"));
        }
    }

    let rows = args
        .get("rows")
        .and_then(Value::as_array)
        .unwrap_or(&empty_vec);
    if !(MIN_ROWS..=MAX_ROWS).contains(&rows.len()) {
        return Err(format!(
            "draw_table rows must have {MIN_ROWS} to {MAX_ROWS} rows (got {})",
            rows.len()
        ));
    }
    let expected = columns.len();
    for (i, row) in rows.iter().enumerate() {
        let cells = row.as_array().map(Vec::as_slice).unwrap_or(&[]);
        if cells.len() != expected {
            return Err(format!(
                "row {i} has {} cells, expected {expected}",
                cells.len()
            ));
        }
        for (j, cell) in cells.iter().enumerate() {
            if let Some(s) = cell.as_str() {
                if s.chars().count() > MAX_CELL_CHARS {
                    return Err(format!(
                        "row {i} cell {j} string exceeds {MAX_CELL_CHARS} character limit"
                    ));
                }
            }
        }
    }

    let title_part = args
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|t| {
            let capped: String = t.chars().take(TITLE_CONFIRM_CHARS).collect();
            format!(" \"{capped}\"")
        })
        .unwrap_or_default();
    Ok(format!(
        "Table drawn for user: {} rows x {} columns{}. Shown as a table card in chat; do not repeat the cells in text.",
        rows.len(),
        columns.len(),
        title_part
    ))
}

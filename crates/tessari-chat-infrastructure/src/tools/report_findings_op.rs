//! Structured code-review findings reporting matching upstream Claude Code `ReportFindings`.
//! Read-only and side-effect free: validates the fixed SDK contract, enforces domain bounds
//! (`<=32` findings, `short_summary <=60` chars, `line >=1`) after schema validation because the
//! shared schema validator checks types/enums/required/additionalProperties only, and returns a
//! compact JSON `{count, level?}` confirmation without echoing finding bodies.

use serde_json::{json, Value};
use tessari_chat_core::engines::ToolSpec;

use super::args_validate::validate_tool_args;

const MAX_FINDINGS: usize = 32;
const MAX_SHORT_SUMMARY_CHARS: usize = 60;

const ITEM_KEYS: &[&str] = &[
    "file",
    "line",
    "summary",
    "failure_scenario",
    "short_summary",
    "category",
    "severity",
    "verdict",
    "outcome",
];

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

fn report_findings_schema_string() -> String {
    let item_props = map_json(&[
        (
            "file",
            prop(
                json!({"type": "string", "description": "Repo-relative path of the file the finding points to."}),
            ),
        ),
        (
            "line",
            prop(
                json!({"type": "number", "description": "Optional 1-indexed line number (minimum 1)."}),
            ),
        ),
        (
            "summary",
            prop(
                json!({"type": "string", "description": "Statement of the defect or observation."}),
            ),
        ),
        (
            "failure_scenario",
            prop(
                json!({"type": "string", "description": "Concrete input or state that produces the failure."}),
            ),
        ),
        (
            "short_summary",
            prop(
                json!({"type": "string", "maxLength": 60, "description": "Short label of at most 60 characters."}),
            ),
        ),
        (
            "category",
            prop(
                json!({"type": "string", "description": "Optional short kebab-case category slug."}),
            ),
        ),
        (
            "severity",
            prop(
                json!({"type": "string", "enum": ["important", "pre_existing", "nit"], "description": "Optional severity classification."}),
            ),
        ),
        (
            "verdict",
            prop(
                json!({"type": "string", "enum": ["CONFIRMED", "PLAUSIBLE"], "description": "Verification verdict when a verify pass ran."}),
            ),
        ),
        (
            "outcome",
            prop(
                json!({"type": "string", "enum": ["fixed", "skipped", "no_change_needed"], "description": "Outcome recorded when re-reporting after applying fixes."}),
            ),
        ),
    ]);
    let item_obj = format!(
        "{{\"type\":\"object\",\"additionalProperties\":false,\"properties\":{item_props},\"required\":[\"file\",\"summary\",\"failure_scenario\"]}}"
    );
    let level = prop(
        json!({"type": "string", "enum": ["low", "medium", "high", "xhigh", "max"], "description": "Optional effort level at which findings were produced."}),
    );
    let findings = format!(
        "{{\"type\":\"array\",\"maxItems\":32,\"description\":\"Findings ordered most-severe first, at most 32 per call; empty when none survived.\",\"items\":{item_obj}}}"
    );
    let root_props = map_json(&[("level", level), ("findings", findings)]);
    format!(
        "{{\"type\":\"object\",\"additionalProperties\":false,\"properties\":{root_props},\"required\":[\"findings\"]}}"
    )
}

pub fn report_findings_tool_spec() -> ToolSpec {
    ToolSpec {
        name: "ReportFindings".to_string(),
        description: "Report code-review findings to the user in a structured list, ordered most-severe first, at most 32 per call (an empty findings array is valid when no findings survived verification). Each finding requires file (repo-relative path), summary, and failure_scenario, plus optional 1-indexed line, short_summary (at most 60 characters), category, severity, verdict, and outcome. Pass optional level (low, medium, high, xhigh, max) for the review effort level. Returns a compact count of reported findings.".to_string(),
        parameters_json: report_findings_schema_string(),
    }
}

pub fn execute_report_findings_tool(args: &Value) -> Result<String, String> {
    let schema: Value = serde_json::from_str(&report_findings_schema_string())
        .map_err(|e| format!("internal ReportFindings schema error: {e}"))?;
    validate_tool_args(&schema, args, &["level", "findings"], Some(ITEM_KEYS))?;

    let empty = Vec::new();
    let findings = args
        .get("findings")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    if findings.len() > MAX_FINDINGS {
        return Err(format!(
            "ReportFindings accepts at most {MAX_FINDINGS} findings per call (got {})",
            findings.len()
        ));
    }
    for f in findings {
        if let Some(short) = f.get("short_summary").and_then(Value::as_str) {
            if short.chars().count() > MAX_SHORT_SUMMARY_CHARS {
                return Err(format!(
                    "ReportFindings short_summary must be at most {MAX_SHORT_SUMMARY_CHARS} characters"
                ));
            }
        }
        if let Some(line) = f.get("line") {
            if !line.as_f64().is_some_and(|v| v >= 1.0) {
                return Err("ReportFindings line must be a 1-indexed number >= 1".to_string());
            }
        }
    }

    let mut out = serde_json::Map::new();
    out.insert("count".to_string(), json!(findings.len()));
    if let Some(level) = args.get("level").and_then(Value::as_str) {
        out.insert("level".to_string(), json!(level));
    }
    serde_json::to_string(&Value::Object(out))
        .map_err(|e| format!("ReportFindings failed to encode result JSON: {e}"))
}

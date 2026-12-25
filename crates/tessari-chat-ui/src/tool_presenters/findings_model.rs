//! Pure `ReportFindings` arguments -> `FindingsModel` builder (`R-006` findings card).

use serde_json::Value;

use super::{PresenterBody, RowPresenter};
use crate::tool_blocks::{CallStatus, ToolCallItem};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingRowModel {
    pub location: String,
    pub headline: String,
    pub meta: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingsModel {
    pub total: usize,
    pub items: Vec<FindingRowModel>,
    pub hidden_items: usize,
    pub level: Option<String>,
}

const MAX_HEADLINE_CHARS: usize = 160;
const MAX_LOCATION_CHARS: usize = 120;
const MAX_META_CHARS: usize = 120;
const CLOSED_ROWS: usize = 3;
const OPEN_ROWS: usize = 32;

fn cap_text(raw: &str, max_chars: usize) -> String {
    let flat = raw.replace(['\n', '\r'], " ");
    let trimmed = flat.trim();
    let total = trimmed.chars().count();
    if total <= max_chars {
        return trimmed.to_string();
    }
    let prefix: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{prefix}...")
}

fn row_model(v: &Value) -> Option<FindingRowModel> {
    let file = v.get("file")?.as_str()?;
    let summary = v.get("summary")?.as_str()?;
    if file.trim().is_empty() {
        return None;
    }
    let clean_file = cap_text(file, MAX_LOCATION_CHARS);
    let location = match v.get("line").and_then(Value::as_u64) {
        Some(n) => format!("{clean_file}:{n}"),
        None => clean_file,
    };
    let headline = v
        .get("short_summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| cap_text(s, MAX_HEADLINE_CHARS))
        .unwrap_or_else(|| cap_text(summary, MAX_HEADLINE_CHARS));
    let meta_parts: Vec<String> = ["severity", "verdict", "category", "outcome"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| cap_text(s, 40))
        .collect();
    let meta = cap_text(&meta_parts.join(" | "), MAX_META_CHARS);
    Some(FindingRowModel {
        location,
        headline,
        meta,
    })
}

pub(super) fn build_findings_model(args: &Value, expanded: bool) -> Option<FindingsModel> {
    let arr = args.get("findings")?.as_array()?;
    let all: Vec<FindingRowModel> = arr.iter().map(row_model).collect::<Option<Vec<_>>>()?;
    let total = all.len();
    let cap = if expanded { OPEN_ROWS } else { CLOSED_ROWS };
    let items: Vec<FindingRowModel> = all.into_iter().take(cap).collect();
    let hidden_items = total.saturating_sub(items.len());
    let level = args
        .get("level")
        .and_then(Value::as_str)
        .map(|s| cap_text(s, 20));
    Some(FindingsModel {
        total,
        items,
        hidden_items,
        level,
    })
}

pub(super) fn present_report_findings(
    item: &ToolCallItem,
    expanded: bool,
    error_preview: Option<String>,
) -> RowPresenter {
    let args: Value = serde_json::from_str(&item.arguments).unwrap_or(Value::Null);
    if item.status != CallStatus::Failed {
        if let Some(model) = build_findings_model(&args, expanded) {
            let summary = if model.total == 0 {
                "No findings reported".to_string()
            } else {
                format!("Findings reported: {}", model.total)
            };
            return RowPresenter {
                summary,
                body: PresenterBody::Findings(model),
                error_preview,
            };
        }
    }
    let cap = if expanded { 20 } else { 0 };
    let all: Vec<String> = item
        .output
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    let hidden_lines = all.len().saturating_sub(cap);
    let lines = all.into_iter().take(cap).collect();
    RowPresenter {
        summary: item.target.clone(),
        body: PresenterBody::Text(super::TextPreviewModel {
            lines,
            hidden_lines,
        }),
        error_preview,
    }
}

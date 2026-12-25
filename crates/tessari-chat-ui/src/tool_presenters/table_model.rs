//! Pure `draw_table` arguments -> `TableModel` builder (`R-006` table family).

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCellModel {
    pub text: String,
    pub is_numeric: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableModel {
    pub title: Option<String>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<TableCellModel>>,
    pub row_count: usize,
    pub hidden_rows: usize,
}

const MAX_CELL_DISPLAY_CHARS: usize = 500;
const MAX_TITLE_DISPLAY_CHARS: usize = 120;

fn cap_text(raw: &str, max_chars: usize) -> String {
    let mut iter = raw.chars();
    let prefix: String = iter.by_ref().take(max_chars.saturating_sub(1)).collect();
    if iter.next().is_some() {
        format!("{prefix}\u{2026}")
    } else {
        raw.to_string()
    }
}

fn cell_of(v: &Value) -> Option<TableCellModel> {
    if v.is_number() {
        return Some(TableCellModel {
            text: v.to_string(),
            is_numeric: true,
        });
    }
    v.as_str().map(|s| TableCellModel {
        text: cap_text(s, MAX_CELL_DISPLAY_CHARS),
        is_numeric: false,
    })
}

pub(super) fn build_table_model(args: &Value, expanded: bool) -> Option<TableModel> {
    let cols_val = args.get("columns")?.as_array()?;
    if cols_val.is_empty() {
        return None;
    }
    let columns: Vec<String> = cols_val
        .iter()
        .map(|c| c.as_str().map(str::to_string))
        .collect::<Option<Vec<String>>>()?;
    let rows_val = args.get("rows")?.as_array()?;
    if rows_val.is_empty() {
        return None;
    }
    let width = columns.len();
    let mut all_rows = Vec::with_capacity(rows_val.len().min(100));
    for r in rows_val {
        let cells = r.as_array()?;
        if cells.len() != width {
            return None;
        }
        let built: Vec<TableCellModel> = cells.iter().map(cell_of).collect::<Option<Vec<_>>>()?;
        all_rows.push(built);
    }
    let row_count = all_rows.len();
    let cap = if expanded { 100 } else { 20 };
    let rows: Vec<Vec<TableCellModel>> = all_rows.into_iter().take(cap).collect();
    let hidden_rows = row_count.saturating_sub(rows.len());
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| cap_text(s, MAX_TITLE_DISPLAY_CHARS));
    Some(TableModel {
        title,
        columns,
        rows,
        row_count,
        hidden_rows,
    })
}

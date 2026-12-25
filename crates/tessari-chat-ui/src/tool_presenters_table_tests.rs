//! Pure tests for `draw_table` `TableModel` and row label mapping.

use super::{present_item, PresenterBody};
use crate::tool_blocks::{row_verb, target_from_args, CallStatus, ToolCallItem};

fn draw_item(args: &str, output: &str, status: CallStatus) -> ToolCallItem {
    ToolCallItem {
        key: "m1:0".to_string(),
        result_message_id: None,
        call_id: Some("c1".to_string()),
        name: "draw_table".to_string(),
        verb: row_verb("draw_table"),
        target: target_from_args("draw_table", args),
        status,
        output: output.to_string(),
        size_label: None,
        arguments: args.to_string(),
    }
}

#[test]
fn draw_table_has_clean_label_and_target() {
    assert_eq!(row_verb("draw_table"), "Table");
    let t1 = target_from_args(
        "draw_table",
        r#"{"title":"Team scores","columns":["A"],"rows":[["x"]]}"#,
    );
    assert_eq!(t1, "Team scores");
    let t2 = target_from_args(
        "draw_table",
        r#"{"columns":["Alpha","Beta"],"rows":[["x","y"]]}"#,
    );
    assert!(t2.contains("Alpha") && !t2.contains('_'), "{t2}");
}

#[test]
fn draw_table_model_formats_numbers_as_ints_and_aligns_numeric_cells() {
    let args = r#"{"title":"Metrics","columns":["Name","Count","Rate"],"rows":[["alpha",5,0.5],["beta",12,1.25]]}"#;
    let it = draw_item(
        args,
        "Table drawn for user: 2 rows x 3 columns.",
        CallStatus::Done,
    );
    let p = present_item(&it, false);
    match p.body {
        PresenterBody::Table(m) => {
            assert_eq!(m.title.as_deref(), Some("Metrics"));
            assert_eq!(m.columns, vec!["Name", "Count", "Rate"]);
            assert_eq!(m.row_count, 2);
            assert_eq!(m.rows.len(), 2);
            assert_eq!(m.hidden_rows, 0);
            assert_eq!(m.rows[0][0].text, "alpha");
            assert!(!m.rows[0][0].is_numeric);
            assert_eq!(
                m.rows[0][1].text, "5",
                "integer must render as 5, never 5.0"
            );
            assert!(m.rows[0][1].is_numeric);
            assert_eq!(m.rows[0][2].text, "0.5");
            assert!(m.rows[0][2].is_numeric);
        }
        other => panic!("expected Table body, got {other:?}"),
    }
}

#[test]
fn draw_table_row_caps_loss_accounting_and_cell_char_cap() {
    let rows: Vec<String> = (0..50).map(|i| format!(r#"["r{i}"]"#)).collect();
    let args = format!(r#"{{"columns":["K"],"rows":[{}]}}"#, rows.join(","));
    let collapsed = present_item(&draw_item(&args, "ok", CallStatus::Done), false);
    match collapsed.body {
        PresenterBody::Table(m) => {
            assert_eq!(m.row_count, 50);
            assert_eq!(m.rows.len(), 20, "collapsed table caps rows at 20");
            assert_eq!(m.hidden_rows, 30);
            assert_eq!(m.rows.len() + m.hidden_rows, m.row_count);
        }
        other => panic!("expected Table collapsed, got {other:?}"),
    }
    let expanded = present_item(&draw_item(&args, "ok", CallStatus::Done), true);
    match expanded.body {
        PresenterBody::Table(m) => {
            assert_eq!(m.rows.len(), 50);
            assert_eq!(m.hidden_rows, 0);
        }
        other => panic!("expected Table expanded, got {other:?}"),
    }

    let long_cell = "x".repeat(600);
    let largs = serde_json::json!({"columns": ["Text"], "rows": [[long_cell]]}).to_string();
    match present_item(&draw_item(&largs, "ok", CallStatus::Done), true).body {
        PresenterBody::Table(m) => {
            assert!(
                m.rows[0][0].text.chars().count() <= 500,
                "cell display exceeds 500 chars"
            );
            assert!(
                m.rows[0][0].text.ends_with('\u{2026}'),
                "capped cell ends with ellipsis"
            );
        }
        other => panic!("expected Table long cell, got {other:?}"),
    }
}

#[test]
fn draw_table_malformed_args_or_failed_falls_back_cleanly() {
    let bad = present_item(&draw_item("{not-json", "ok", CallStatus::Done), false);
    assert!(!matches!(bad.body, PresenterBody::Table(_)));
    let failed = present_item(
        &draw_item("{}", "error: invalid table", CallStatus::Failed),
        false,
    );
    assert!(failed.error_preview.is_some());
}

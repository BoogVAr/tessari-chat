//! Pure contract tests for `NotebookEdit` and `ReportFindings` labels and presenters (`R-006`).

use serde_json::json;

use super::*;
use crate::tool_blocks::{group_line_for_tools, row_verb, target_from_args};

fn item(name: &str, args: &str, output: &str, status: CallStatus) -> ToolCallItem {
    ToolCallItem {
        key: format!("m1:0-{name}"),
        result_message_id: None,
        call_id: Some("c1".to_string()),
        name: name.to_string(),
        verb: row_verb(name),
        target: target_from_args(name, args),
        status,
        output: output.to_string(),
        size_label: None,
        arguments: args.to_string(),
    }
}

fn five_findings_args() -> String {
    json!({
        "level": "high",
        "findings": [
            {"file": "src/a.rs", "line": 7, "summary": "summary zero long", "failure_scenario": "f0", "short_summary": "short zero", "severity": "important", "verdict": "CONFIRMED"},
            {"file": "src/b.rs", "summary": "summary one fallback", "failure_scenario": "f1", "severity": "nit"},
            {"file": "src/c.rs", "line": 12, "summary": "summary two", "failure_scenario": "f2"},
            {"file": "src/d.rs", "summary": "summary three", "failure_scenario": "f3"},
            {"file": "src/e.rs", "summary": "summary four", "failure_scenario": "f4"}
        ]
    })
    .to_string()
}

#[test]
fn ext_tools_have_human_verbs_targets_and_group_packing() {
    assert_eq!(row_verb("NotebookEdit"), "Edit notebook");
    assert_eq!(row_verb("ReportFindings"), "Report findings");
    for n in ["NotebookEdit", "ReportFindings"] {
        assert!(
            !row_verb(n).contains('_'),
            "verb without underscore for {n}"
        );
    }

    let nb_default = target_from_args(
        "NotebookEdit",
        r#"{"notebook_path":"notebooks/book.ipynb","cell_id":"c1","new_source":"x"}"#,
    );
    assert!(
        nb_default.contains("book.ipynb"),
        "target names notebook: {nb_default}"
    );
    assert!(
        !nb_default.contains("replace"),
        "default replace needs no noisy suffix: {nb_default}"
    );

    let nb_insert = target_from_args(
        "NotebookEdit",
        r#"{"notebook_path":"notebooks/book.ipynb","new_source":"x","cell_type":"code","edit_mode":"insert"}"#,
    );
    assert!(
        nb_insert.contains("book.ipynb") && nb_insert.contains("insert"),
        "insert target: {nb_insert}"
    );

    let rf_target = target_from_args("ReportFindings", &five_findings_args());
    assert!(
        rf_target.contains("5 findings"),
        "findings target: {rf_target}"
    );

    assert_eq!(
        group_line_for_tools(&["NotebookEdit", "edit"], 0),
        "Edited 2 files"
    );
    assert_eq!(group_line_for_tools(&["ReportFindings"], 0), "");
}

#[test]
fn report_findings_presenter_model_caps_order_and_non_color_meta() {
    let it = item(
        "ReportFindings",
        &five_findings_args(),
        r#"{"count":5,"level":"high"}"#,
        CallStatus::Done,
    );
    let closed = present_item(&it, false);
    assert_eq!(closed.summary, "Findings reported: 5");
    let m = match closed.body {
        PresenterBody::Findings(m) => m,
        other => panic!("expected Findings body on closed row, got {other:?}"),
    };
    assert_eq!(m.total, 5);
    assert_eq!(m.items.len(), 3, "closed card caps visible rows at 3");
    assert_eq!(m.hidden_items, 2);
    assert_eq!(m.level.as_deref(), Some("high"));

    let r0 = &m.items[0];
    assert!(
        r0.location.contains("src/a.rs") && r0.location.contains('7'),
        "location with line: {}",
        r0.location
    );
    assert_eq!(r0.headline, "short zero");
    assert!(
        r0.meta.contains("important"),
        "severity in non-color meta: {}",
        r0.meta
    );
    assert!(
        r0.meta.contains("CONFIRMED"),
        "verdict in non-color meta: {}",
        r0.meta
    );

    let r1 = &m.items[1];
    assert_eq!(r1.location, "src/b.rs");
    assert_eq!(r1.headline, "summary one fallback");

    let open = present_item(&it, true);
    let mo = match open.body {
        PresenterBody::Findings(m) => m,
        other => panic!("expected Findings body on expanded row, got {other:?}"),
    };
    assert_eq!(mo.items.len(), 5);
    assert_eq!(mo.hidden_items, 0);

    let long_short = "x".repeat(220);
    let long_args = json!({
        "findings": [{"file": "a.rs", "summary": "s", "failure_scenario": "f", "short_summary": long_short}]
    })
    .to_string();
    let lp = present_item(
        &item(
            "ReportFindings",
            &long_args,
            r#"{"count":1}"#,
            CallStatus::Done,
        ),
        false,
    );
    if let PresenterBody::Findings(lm) = lp.body {
        assert!(
            lm.items[0].headline.chars().count() <= 160,
            "long headline bounded: {}",
            lm.items[0].headline.len()
        );
        assert!(
            lm.items[0].headline.ends_with("..."),
            "ellipsis suffix marks truncation"
        );
    } else {
        panic!("expected Findings body for single long finding");
    }
}

#[test]
fn report_findings_empty_failed_and_malformed_states() {
    let empty = item(
        "ReportFindings",
        r#"{"findings":[]}"#,
        r#"{"count":0}"#,
        CallStatus::Done,
    );
    let ep = present_item(&empty, false);
    assert_eq!(ep.summary, "No findings reported");
    match ep.body {
        PresenterBody::Findings(m) => {
            assert_eq!(m.total, 0);
            assert!(m.items.is_empty());
        }
        other => panic!("empty findings must still build zero-state Findings card, got {other:?}"),
    }

    let failed = item(
        "ReportFindings",
        r#"{"findings":[]}"#,
        "error: ReportFindings accepts at most 32 findings per call (got 33)",
        CallStatus::Failed,
    );
    let fp = present_item(&failed, false);
    assert!(
        !matches!(fp.body, PresenterBody::Findings(_)),
        "failed ReportFindings must not render findings card"
    );
    assert!(
        fp.error_preview.as_deref().unwrap_or("").contains("32"),
        "failed row shows bounded error excerpt naming refusal: {:?}",
        fp.error_preview
    );

    for bad in [
        r#"{"findings":"not-an-array"}"#,
        r#"{"findings":[{"file":"x.rs"}]}"#,
        "not json",
    ] {
        let bp = present_item(
            &item("ReportFindings", bad, "raw output", CallStatus::Done),
            false,
        );
        assert!(
            !matches!(bp.body, PresenterBody::Findings(_)),
            "malformed args must fall back without fake card: {bad}"
        );
    }
}

#[test]
fn notebook_edit_presenter_compact_and_error_preview() {
    let ok = item(
        "NotebookEdit",
        r#"{"notebook_path":"nb.ipynb","cell_id":"c1","new_source":"print(1)"}"#,
        "NotebookEdit replace updated cell c1 in nb.ipynb.",
        CallStatus::Done,
    );
    let p = present_item(&ok, false);
    assert!(
        p.summary.contains("nb.ipynb"),
        "summary names notebook: {}",
        p.summary
    );
    match p.body {
        PresenterBody::Text(t) => assert!(t.lines.len() <= 1, "closed preview at most one line"),
        other => panic!("expected compact text body for NotebookEdit, got {other:?}"),
    }

    let bad = item(
        "NotebookEdit",
        r#"{"notebook_path":"nb.ipynb","new_source":"x"}"#,
        "error: NotebookEdit replace mode requires cell_id",
        CallStatus::Failed,
    );
    let bp = present_item(&bad, false);
    assert!(bp
        .error_preview
        .as_deref()
        .unwrap_or("")
        .contains("cell_id"));
}

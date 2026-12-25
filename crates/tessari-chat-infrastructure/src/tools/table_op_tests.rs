//! Unit tests for `draw_table` schema, domain refusals and dispatch reachability.

use serde_json::{json, Value};

use super::table_op::{draw_table_tool_spec, execute_draw_table_tool};
use super::{describe_call, execute_tool, is_read_only, tool_specs};

fn valid_args() -> Value {
    json!({
        "title": "Quarterly metrics",
        "columns": ["Name", "Revenue", "Delta"],
        "rows": [["North", 120, 1.5], ["South", "pending", -2]]
    })
}

fn invalid_case(mutate: impl FnOnce(&mut Value)) -> Value {
    let mut v = valid_args();
    mutate(&mut v);
    v
}

#[test]
fn draw_table_schema_is_strict_and_bounded() {
    let spec = draw_table_tool_spec();
    assert_eq!(spec.name, "draw_table");
    assert!(!spec.description.trim().is_empty());
    let s: Value = serde_json::from_str(&spec.parameters_json).expect("valid schema JSON");
    assert_eq!(s["type"], "object");
    assert_eq!(s["additionalProperties"], json!(false));
    let required = s["required"].as_array().expect("required array");
    assert!(required.contains(&json!("columns")) && required.contains(&json!("rows")));
    assert!(!required.contains(&json!("title")));
    assert_eq!(s["properties"]["title"]["type"], "string");
    assert_eq!(s["properties"]["columns"]["type"], "array");
    assert_eq!(s["properties"]["columns"]["minItems"], json!(1));
    assert_eq!(s["properties"]["columns"]["maxItems"], json!(12));
    assert_eq!(s["properties"]["rows"]["type"], "array");
    assert_eq!(s["properties"]["rows"]["minItems"], json!(1));
    assert_eq!(s["properties"]["rows"]["maxItems"], json!(100));
    assert_eq!(s["properties"]["rows"]["items"]["type"], "array");
    assert!(s["properties"]["rows"]["items"]["items"]
        .get("oneOf")
        .is_some());

    let all = tool_specs();
    let matches: Vec<_> = all.iter().filter(|t| t.name == "draw_table").collect();
    assert_eq!(
        matches.len(),
        1,
        "draw_table offered exactly once in tool_specs"
    );
    assert!(is_read_only("draw_table"), "draw_table must be read-only");
}

#[test]
fn draw_table_valid_input_gives_short_confirmation_without_cell_echo() {
    let mut rows = Vec::new();
    for r in 0..50 {
        let mut row = Vec::new();
        for c in 0..5 {
            row.push(json!(format!("cell-secret-marker-{r}-{c}")));
        }
        rows.push(Value::Array(row));
    }
    let args = json!({
        "title": "50x5 benchmark table",
        "columns": ["c1", "c2", "c3", "c4", "c5"],
        "rows": rows,
    });
    let out = execute_draw_table_tool(&args).expect("valid 50x5 table accepted");
    assert!(
        out.chars().count() < 300,
        "wire output too long ({}): {out}",
        out.chars().count()
    );
    assert!(
        !out.contains("cell-secret-marker"),
        "confirmation echoed cells: {out}"
    );
    assert!(
        out.contains("50 rows") && out.contains("5 columns"),
        "missing counts: {out}"
    );
    assert!(out.contains("50x5 benchmark table"), "missing title: {out}");

    let ok_default = execute_draw_table_tool(&valid_args()).expect("mixed string/number cells ok");
    assert!(
        ok_default.contains("2 rows") && ok_default.contains("3 columns"),
        "{ok_default}"
    );
}

#[test]
fn draw_table_refusals_name_expected_failures() {
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "empty columns",
            invalid_case(|v| v["columns"] = json!([])),
            "columns",
        ),
        (
            "13 columns",
            invalid_case(|v| {
                v["columns"] = json!((0..13).map(|i| format!("c{i}")).collect::<Vec<_>>())
            }),
            "12",
        ),
        (
            "row width mismatch",
            invalid_case(|v| v["rows"][1] = json!(["only-one"])),
            "row 1 has 1 cells, expected 3",
        ),
        (
            "blank column label",
            invalid_case(|v| v["columns"][0] = json!("   ")),
            "blank",
        ),
        (
            "101 rows",
            invalid_case(|v| {
                let good_row = json!(["a", 1, 2]);
                v["rows"] = Value::Array((0..101).map(|_| good_row.clone()).collect());
            }),
            "100",
        ),
        ("zero rows", invalid_case(|v| v["rows"] = json!([])), "rows"),
        (
            "cell string too long",
            invalid_case(|v| v["rows"][0][1] = json!("x".repeat(4001))),
            "4000",
        ),
        (
            "extra root property",
            invalid_case(|v| v["extra"] = json!(1)),
            "additionalProperties: false",
        ),
        (
            "missing rows",
            invalid_case(|v| v["rows"] = Value::Null),
            "rows",
        ),
    ];
    for (label, args, needle) in cases {
        let err = execute_draw_table_tool(&args).expect_err(label);
        assert!(
            err.contains(needle),
            "{label}: expected refusal containing {needle:?}, got {err:?}"
        );
    }

    for bad_cell in [json!(true), json!(null), json!({"k": 1}), json!([1])] {
        let args = invalid_case(|v| v["rows"][0][1] = bad_cell);
        let err = execute_draw_table_tool(&args).expect_err("non-string/number cell refused");
        assert!(
            err.starts_with("invalid arguments:"),
            "validator refusal expected: {err}"
        );
    }

    let extra_missing = json!({"columns": ["a"]});
    let err = execute_draw_table_tool(&extra_missing).expect_err("missing rows refused");
    assert!(err.contains("missing required property \"rows\""), "{err}");
}

#[test]
fn draw_table_reaches_real_session_tool_dispatch() {
    let args = serde_json::to_string(&valid_args()).expect("serialize args");
    let out = execute_tool("draw_table", &args, Some("/tmp"))
        .expect("draw_table must execute through execute_tool_session dispatch");
    assert!(out.contains("2 rows") && out.contains("3 columns"), "{out}");
}

#[test]
fn draw_table_describe_call_uses_title_or_first_column() {
    assert_eq!(
        describe_call(
            "draw_table",
            r#"{"title":"Metrics","columns":["Name"],"rows":[["a"]]}"#
        ),
        "Metrics"
    );
    assert_eq!(
        describe_call(
            "draw_table",
            r#"{"columns":["First","Second"],"rows":[["a","b"]]}"#
        ),
        "First"
    );
}

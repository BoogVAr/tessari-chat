//! Contract tests for upstream Claude Code `ReportFindings` (RED before implementation).
//! Source anchors (retrieved 2026-12-25):
//! `agent-sdk/typescript.md` `ReportFindingsInput` lines 4069-4082,
//! `ReportFindingsOutput` lines 5091-5105, and prose semantics lines 4085-4097.

use serde_json::{json, Value};

use super::{describe_call, execute_tool_with_roots, is_read_only, tool_specs};

fn spec_for() -> tessari_chat_core::engines::ToolSpec {
    tool_specs()
        .into_iter()
        .find(|s| s.name == "ReportFindings")
        .unwrap_or_else(|| panic!("missing ReportFindings schema in tool_specs()"))
}

fn finding(idx: usize) -> Value {
    json!({
        "file": format!("src/module_{idx}.rs"),
        "line": idx + 1,
        "summary": format!("defect {idx}"),
        "failure_scenario": format!("SECRET_FAILURE_SCENARIO_MARKER_{idx}"),
        "short_summary": format!("short {idx}"),
        "category": "correctness",
        "severity": "important",
        "verdict": "CONFIRMED"
    })
}

#[test]
fn report_findings_schema_matches_sdk_fields_order_and_enums() {
    let s = spec_for();
    assert!(
        is_read_only("ReportFindings"),
        "reporting has no fs/process side effects"
    );
    let raw = &s.parameters_json;
    let props_start = raw
        .find("\"properties\":{")
        .unwrap_or_else(|| panic!("properties open in {raw}"));
    let root_props = &raw[props_start..];
    let l_pos = root_props.find("\"level\":").unwrap_or(0);
    let f_pos = root_props.find("\"findings\":").unwrap_or(0);
    assert!(
        l_pos < f_pos && l_pos > 0,
        "level before findings: {root_props}"
    );

    let sc: Value = serde_json::from_str(raw).unwrap_or_else(|e| panic!("valid schema json: {e}"));
    assert_eq!(sc["type"], "object");
    assert_eq!(sc["additionalProperties"], false);
    assert_eq!(sc["required"], json!(["findings"]));
    assert_eq!(
        sc["properties"]["level"]["enum"],
        json!(["low", "medium", "high", "xhigh", "max"])
    );
    assert_eq!(sc["properties"]["findings"]["maxItems"], json!(32));

    let item = &sc["properties"]["findings"]["items"];
    assert_eq!(item["type"], "object");
    assert_eq!(item["additionalProperties"], false);
    assert_eq!(
        item["required"],
        json!(["file", "summary", "failure_scenario"])
    );
    assert_eq!(item["properties"]["line"]["type"], "number");
    assert_eq!(item["properties"]["short_summary"]["maxLength"], json!(60));
    assert_eq!(
        item["properties"]["severity"]["enum"],
        json!(["important", "pre_existing", "nit"])
    );
    assert_eq!(
        item["properties"]["verdict"]["enum"],
        json!(["CONFIRMED", "PLAUSIBLE"])
    );
    assert_eq!(
        item["properties"]["outcome"]["enum"],
        json!(["fixed", "skipped", "no_change_needed"])
    );

    let items_pos = raw
        .find("\"items\":{\"type\":\"object\"")
        .unwrap_or_else(|| panic!("items object in {raw}"));
    let tail = &raw[items_pos..];
    let end_pos = tail
        .find("\"required\":[\"file\"")
        .unwrap_or_else(|| panic!("item required in {tail}"));
    let item_json = &tail[..end_pos];
    let expected_order = [
        "\"file\":",
        "\"line\":",
        "\"summary\":",
        "\"failure_scenario\":",
        "\"short_summary\":",
        "\"category\":",
        "\"severity\":",
        "\"verdict\":",
        "\"outcome\":",
    ];
    let mut prev = None;
    for k in expected_order {
        let pos = item_json
            .find(k)
            .unwrap_or_else(|| panic!("item key {k} missing in {item_json}"));
        if let Some(p) = prev {
            assert!(pos > p, "item order for {k}");
        }
        prev = Some(pos);
    }

    let d = describe_call(
        "ReportFindings",
        r#"{"findings":[{"file":"src/a.rs","summary":"Null deref on empty","failure_scenario":"empty vec"}]}"#,
    );
    assert!(
        !d.is_empty(),
        "describe_call target non-empty for ReportFindings"
    );
}

#[test]
fn report_findings_valid_32_and_empty_return_compact_count_json() {
    let items: Vec<Value> = (0..32).map(finding).collect();
    let out = execute_tool_with_roots(
        "ReportFindings",
        &json!({"level": "high", "findings": items}).to_string(),
        None,
        &[],
    )
    .unwrap_or_else(|e| panic!("32 findings must pass: {e}"));
    assert!(
        out.len() < 300,
        "wire confirmation bounded, got {} chars: {out}",
        out.len()
    );
    assert!(
        !out.contains("SECRET_FAILURE_SCENARIO_MARKER"),
        "wire confirmation must not echo full failure_scenario bodies: {out}"
    );
    let v: Value =
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("compact JSON output: {e}"));
    assert_eq!(v["count"], json!(32));
    assert_eq!(v["level"], json!("high"));

    let empty = execute_tool_with_roots("ReportFindings", r#"{"findings":[]}"#, None, &[])
        .unwrap_or_else(|e| panic!("empty findings allowed by upstream doc: {e}"));
    let ve: Value = serde_json::from_str(&empty).unwrap_or_else(|e| panic!("JSON: {e}"));
    assert_eq!(ve["count"], json!(0));
}

#[test]
fn report_findings_refusals_enforce_32_60_line_and_enums() {
    let too_many: Vec<Value> = (0..33).map(finding).collect();
    let e33 = execute_tool_with_roots(
        "ReportFindings",
        &json!({"findings": too_many}).to_string(),
        None,
        &[],
    )
    .err()
    .unwrap_or_default();
    assert!(
        e33.contains("32"),
        "33 findings refusal names cap 32: {e33}"
    );
    assert!(!e33.contains("unknown tool"));

    let mut long_s = finding(1);
    long_s["short_summary"] = json!("x".repeat(61));
    let e60 = execute_tool_with_roots(
        "ReportFindings",
        &json!({"findings": [long_s]}).to_string(),
        None,
        &[],
    )
    .err()
    .unwrap_or_default();
    assert!(
        e60.contains("60"),
        "short_summary >60 refusal names 60: {e60}"
    );

    let mut zero_line = finding(0);
    zero_line["line"] = json!(0);
    let e_line = execute_tool_with_roots(
        "ReportFindings",
        &json!({"findings": [zero_line]}).to_string(),
        None,
        &[],
    )
    .err()
    .unwrap_or_default()
    .to_lowercase();
    assert!(
        e_line.contains("line"),
        "line=0 refusal names line: {e_line}"
    );

    let e_missing = execute_tool_with_roots(
        "ReportFindings",
        r#"{"findings":[{"file":"a.rs","summary":"s"}]}"#,
        None,
        &[],
    )
    .err()
    .unwrap_or_default();
    assert!(
        e_missing.contains("failure_scenario"),
        "missing field refusal names failure_scenario: {e_missing}"
    );

    let mut bad_sev = finding(0);
    bad_sev["severity"] = json!("fatal");
    let e_sev = execute_tool_with_roots(
        "ReportFindings",
        &json!({"findings": [bad_sev]}).to_string(),
        None,
        &[],
    )
    .err()
    .unwrap_or_default();
    assert!(
        e_sev.contains("severity"),
        "bad severity refusal names field: {e_sev}"
    );

    let e_extra = execute_tool_with_roots(
        "ReportFindings",
        r#"{"findings":[],"unexpected_root":1}"#,
        None,
        &[],
    )
    .err()
    .unwrap_or_default();
    assert!(
        e_extra.contains("unexpected_root"),
        "extra property refusal: {e_extra}"
    );
}

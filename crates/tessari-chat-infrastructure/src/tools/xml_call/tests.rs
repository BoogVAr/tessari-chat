use super::extract_tool_calls;

#[test]
fn test_hermes_xml_block_parses_with_live_fixture_and_surrounding_text() {
    let block = "<tool_call>\n<function=read_skill_ref>\n<parameter=skill>\nbgv-using-framework\n</parameter>\n<parameter=reference>\n*\n</parameter>\n</function>\n</tool_call>";
    let (clean, calls, unread) = extract_tool_calls(block);
    assert_eq!(clean, "");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "read_skill_ref");
    assert_eq!(unread, 0);
    let args: serde_json::Value = serde_json::from_str(&calls[0].1).expect("args json");
    assert_eq!(args["skill"], "bgv-using-framework");
    assert_eq!(args["reference"], "*");

    let wrapped = format!("Checking that skill.\n\n{block}\n");
    let (clean2, calls2, unread2) = extract_tool_calls(&wrapped);
    assert_eq!(clean2, "Checking that skill.");
    assert_eq!(calls2.len(), 1);
    assert_eq!(unread2, 0);
}

#[test]
fn test_json_envelope_inside_tool_call_parses_both_arguments_forms() {
    let raw_obj = r#"<tool_call>
{"name": "list_files", "arguments": {"path": "src", "recursive": true}}
</tool_call>"#;
    let (clean, calls, unread) = extract_tool_calls(raw_obj);
    assert_eq!(clean, "");
    assert_eq!(unread, 0);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "list_files");
    let args: serde_json::Value = serde_json::from_str(&calls[0].1).expect("args json");
    assert_eq!(args["path"], "src");
    assert_eq!(args["recursive"], true);

    let raw_str =
        r#"<tool_call>{"name":"list_files","arguments":"{\"path\":\"docs\"}"}</tool_call>"#;
    let (_, calls2, unread2) = extract_tool_calls(raw_str);
    assert_eq!(unread2, 0);
    let args2: serde_json::Value = serde_json::from_str(&calls2[0].1).expect("args2 json");
    assert_eq!(args2["path"], "docs");

    let no_args = r#"<tool_call>{"name":"get_working_dir"}</tool_call>"#;
    let (_, calls3, unread3) = extract_tool_calls(no_args);
    assert_eq!(unread3, 0);
    assert_eq!(calls3[0].1, "{}");
}

#[test]
fn test_unclosed_tool_call_tail_is_counted_unread_and_never_executed() {
    let text = "Writing now.\n<tool_call>\n<function=write_file>\n<parameter=path>\na.txt\n</parameter>\n<parameter=content>\nhalf written content without closer";
    let (clean, calls, unread) = extract_tool_calls(text);
    assert_eq!(clean, "Writing now.");
    assert!(
        calls.is_empty(),
        "partial write must never execute: {calls:?}"
    );
    assert_eq!(unread, 1);

    // A closed valid call followed by an unclosed tail still runs only the closed call.
    let mixed = "<tool_call><function=list_files></function></tool_call>\n<tool_call><function=delete_file>\n<parameter=path>\nimportant";
    let (clean2, calls2, unread2) = extract_tool_calls(mixed);
    assert_eq!(clean2, "");
    assert_eq!(calls2.len(), 1);
    assert_eq!(calls2[0].0, "list_files");
    assert_eq!(unread2, 1);
}

#[test]
fn test_unparseable_closed_block_counts_unread() {
    let text = "<tool_call>this is not json or a function block</tool_call>";
    let (clean, calls, unread) = extract_tool_calls(text);
    assert_eq!(clean, "");
    assert!(calls.is_empty());
    assert_eq!(unread, 1);
}

#[test]
fn test_string_parameters_preserve_indentation_and_spaces() {
    let edit_block = "<tool_call><function=edit_file>\n<parameter=path>\nsrc/lib.rs\n</parameter>\n<parameter=old_text>\n    if x {\n        foo()\n    }\n</parameter>\n<parameter=new_text>\n  spaced  \n</parameter>\n</function></tool_call>";
    let (_, calls, unread) = extract_tool_calls(edit_block);
    assert_eq!(unread, 0);
    let args: serde_json::Value = serde_json::from_str(&calls[0].1).expect("args");
    assert_eq!(args["path"], "src/lib.rs");
    assert_eq!(args["old_text"], "    if x {\n        foo()\n    }");
    assert_eq!(args["new_text"], "  spaced  ");

    // Whitespace-padded parameter key tag name does not shift value offset.
    let padded = "<tool_call><function=write_file><parameter= path >out.txt</parameter><parameter=content>\n    keep indent\n</parameter></function></tool_call>";
    let (_, calls2, unread2) = extract_tool_calls(padded);
    assert_eq!(unread2, 0);
    let args2: serde_json::Value = serde_json::from_str(&calls2[0].1).expect("args2");
    assert_eq!(args2["path"], "out.txt");
    assert_eq!(args2["content"], "    keep indent");
}

#[test]
fn test_non_string_parameters_coerce_from_tool_schema_types() {
    let list = "<tool_call><function=list_files><parameter=path>.</parameter><parameter=recursive>True</parameter></function></tool_call>";
    let (_, calls, _) = extract_tool_calls(list);
    let args: serde_json::Value = serde_json::from_str(&calls[0].1).expect("args");
    assert_eq!(
        args["recursive"], true,
        "boolean must be JSON bool, not string"
    );

    let lines = "<tool_call><function=read_lines><parameter=path>a.rs</parameter><parameter=start_line>10</parameter><parameter=end_line>25</parameter></function></tool_call>";
    let (_, calls2, _) = extract_tool_calls(lines);
    let args2: serde_json::Value = serde_json::from_str(&calls2[0].1).expect("args2");
    assert_eq!(args2["start_line"], 10);
    assert_eq!(args2["end_line"], 25);

    let todo = "<tool_call><function=todo_write><parameter=tasks>[{\"content\":\"step\",\"status\":\"done\"}]</parameter></function></tool_call>";
    let (_, calls3, _) = extract_tool_calls(todo);
    let args3: serde_json::Value = serde_json::from_str(&calls3[0].1).expect("args3");
    assert!(args3["tasks"].is_array(), "tasks must be an array: {args3}");
}

#[test]
fn test_missing_parameter_closers_recover_like_strata_and_json_payload_wins() {
    let issue_10203 = "<tool_call>\n<function=edit_file>\n<parameter=oldString>\n\tif err != nil {\n\t\treturn err\n\t}\n<parameter=newString>\n\treturn nil\n<parameter=path>\n/tmp/report.go\n</tool_call>";
    let (_, calls, unread) = extract_tool_calls(issue_10203);
    assert_eq!(unread, 0);
    let args: serde_json::Value = serde_json::from_str(&calls[0].1).expect("args");
    assert_eq!(args["oldString"], "\tif err != nil {\n\t\treturn err\n\t}");
    assert_eq!(args["newString"], "\treturn nil");
    assert_eq!(args["path"], "/tmp/report.go");

    let json_payload = "<tool_call><function=f><json>{\"a\":1}</json></function></tool_call>";
    let (_, calls3, _) = extract_tool_calls(json_payload);
    assert_eq!(calls3[0].1, "{\"a\":1}");
}

//! B5 schema, prompt-section, read-only flag and `oneOf` parity tests.

use super::args_validate::validate_tool_args;
use super::terminal_types::TERMINAL_PROMPT_SECTION;
use super::{describe_call, is_read_only, tool_specs, DSH_TOOL_SECTIONS};

const EXPECTED_STR_REPLACE_EDITOR_PARAMS: &str = r#"{"type":"object","properties":{"command":{"type":"string","description":"The commands to run. Allowed options are: `view`, `create`, `str_replace`, `insert`.","enum":["view","create","str_replace","insert"]},"path":{"type":"string","description":"Absolute path to file or directory, e.g. `/repo/file.py` or `/repo`."},"file_text":{"oneOf":[{"type":"string"},{"type":"null"}],"description":"Required string parameter of `create` command, with the content of the file to be created. A null placeholder is treated as omitted by commands that do not use this parameter."},"insert_line":{"oneOf":[{"type":"integer"},{"type":"null"}],"description":"Required integer parameter of `insert` command. The `new_str` will be inserted AFTER the line `insert_line` of `path`. A null placeholder is treated as omitted by commands that do not use this parameter."},"new_str":{"oneOf":[{"type":"string"},{"type":"null"}],"description":"Optional string parameter of `str_replace` command containing the new string (if omitted, no string will be added). Required string parameter of `insert` command containing the string to insert. A null placeholder is accepted only by commands that do not use this parameter."},"old_str":{"oneOf":[{"type":"string"},{"type":"null"}],"description":"Required string parameter of `str_replace` command containing the string in `path` to replace. A null placeholder is treated as omitted by commands that do not use this parameter."},"view_range":{"oneOf":[{"type":"array","items":{"type":"integer"}},{"type":"null"}],"description":"Optional parameter of `view` command when `path` points to a file. If omitted or null, the full file is shown. If provided, the file will be shown in the indicated line number range, e.g. [11, 12] will show lines 11 and 12. Indexing at 1 to start. Setting `[start_line, -1]` shows all lines from `start_line` to the end of the file."}},"required":["command","path"]}"#;
const EXPECTED_STR_REPLACE_EDITOR_DESC: &str = "Custom editing tool for viewing, creating and editing files\n* State is persistent across command calls and discussions with the user\n* If `path` is a file, `view` displays the result of applying `cat -n`. If `path` is a directory, `view` lists non-hidden files and directories up to 2 levels deep\n* The `create` command cannot be used if the specified `path` already exists as a file\n* If a `command` generates a long output, it will be truncated and marked with `<response clipped>`\n* A null placeholder for a parameter unused by the selected command is treated as omitted. Required parameters still need values; omit `str_replace.new_str` rather than setting it to null when deleting a match\n\nNotes for using the `str_replace` command:\n* The `old_str` parameter should match EXACTLY one or more consecutive lines from the original file. Be mindful of whitespaces!\n* If the `old_str` parameter is not unique in the file, the replacement will not be performed. Make sure to include enough context in `old_str` to make it unique\n* The `new_str` parameter should contain the edited lines that should replace the `old_str`";
const EXPECTED_TERMINAL_OPEN_PARAMS: &str = r#"{"type":"object","properties":{"type":{"type":"string","description":"Registered terminal backend type, usually \"shell\"."},"name":{"type":"string","description":"Optional owner-local display name such as \"main\" or \"gdb\"."},"cwd":{"type":"string","description":"Initial working directory, relative to the Session current directory when not absolute."}},"required":["type"]}"#;
const EXPECTED_TERMINAL_OPEN_DESC: &str = "Create a persistent, owner-isolated terminal session from a registered backend type. Use this for shell or REPL state that must survive across tool calls.";
const EXPECTED_TERMINAL_SEND_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id returned by terminal_open or terminal_list."},"text":{"type":"string","description":"UTF-8 text to write to the terminal."},"submit":{"type":"boolean","description":"Submit Enter after text (default true). Set false for control characters or incomplete REPL input."},"run_in_background":{"type":"boolean","description":"Return a job id immediately; collect with job_output or stop with job_kill."}},"required":["sessionId","text"]}"#;
const EXPECTED_TERMINAL_SEND_DESC: &str = "Send text to a persistent terminal. By default Enter is submitted and the call waits for a prompt, stdin wait, output silence, timeout, or session exit. Background mode returns a job id for job_output/job_kill.";
const EXPECTED_TERMINAL_READ_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id."},"offset":{"type":"number","description":"Newest-relative line offset (default 0)."},"count":{"type":"number","description":"Requested line count (default 500; backend caps apply)."}},"required":["sessionId"]}"#;
const EXPECTED_TERMINAL_READ_DESC: &str =
    "Read a bounded page of retained output from a persistent terminal without sending input.";
const EXPECTED_TERMINAL_SIGNAL_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id."},"signal":{"type":"string","description":"Signal to deliver. Shell-targeted SIGKILL is rejected; use terminal_close.","enum":["SIGINT","SIGTERM","SIGKILL","SIGTSTP","SIGHUP"]}},"required":["sessionId","signal"]}"#;
const EXPECTED_TERMINAL_SIGNAL_DESC: &str =
    "Send an allowed signal to the current foreground process group of a persistent terminal.";
const EXPECTED_TERMINAL_CLOSE_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id."}},"required":["sessionId"]}"#;
const EXPECTED_TERMINAL_CLOSE_DESC: &str =
    "Close one persistent terminal and wait until its captured owned process tree is gone.";
const EXPECTED_TERMINAL_LIST_PARAMS: &str = r#"{"type":"object","properties":{}}"#;
const EXPECTED_TERMINAL_LIST_DESC: &str =
    "List persistent terminal sessions owned by the current agent.";
const EXPECTED_LOAD_WORKSPACE_DEPENDENCIES_PARAMS: &str = r#"{"type":"object","properties":{}}"#;
const EXPECTED_LOAD_WORKSPACE_DEPENDENCIES_DESC: &str = "Get absolute paths to bundled Python and library directories, plus bundled Python distribution versions. Node.js and pnpm paths are included when the payload provides them. Python includes numpy, pandas, python-docx, python-pptx, openpyxl, Pillow, lxml, and XlsxWriter. Use these libraries for Office files unless the user or workspace instructions select another environment. When Node.js and pnpm paths are returned, run pnpm with that Node executable and pnpm script path. This does not change PATH or package-manager settings.";

#[test]
fn b5_all_eight_schemas_and_descriptions_match_node_dump() {
    for (name, exp_params, exp_desc) in [
        (
            "str_replace_editor",
            EXPECTED_STR_REPLACE_EDITOR_PARAMS,
            EXPECTED_STR_REPLACE_EDITOR_DESC,
        ),
        (
            "terminal_open",
            EXPECTED_TERMINAL_OPEN_PARAMS,
            EXPECTED_TERMINAL_OPEN_DESC,
        ),
        (
            "terminal_send",
            EXPECTED_TERMINAL_SEND_PARAMS,
            EXPECTED_TERMINAL_SEND_DESC,
        ),
        (
            "terminal_read",
            EXPECTED_TERMINAL_READ_PARAMS,
            EXPECTED_TERMINAL_READ_DESC,
        ),
        (
            "terminal_signal",
            EXPECTED_TERMINAL_SIGNAL_PARAMS,
            EXPECTED_TERMINAL_SIGNAL_DESC,
        ),
        (
            "terminal_close",
            EXPECTED_TERMINAL_CLOSE_PARAMS,
            EXPECTED_TERMINAL_CLOSE_DESC,
        ),
        (
            "terminal_list",
            EXPECTED_TERMINAL_LIST_PARAMS,
            EXPECTED_TERMINAL_LIST_DESC,
        ),
        (
            "load_workspace_dependencies",
            EXPECTED_LOAD_WORKSPACE_DEPENDENCIES_PARAMS,
            EXPECTED_LOAD_WORKSPACE_DEPENDENCIES_DESC,
        ),
    ] {
        let found = tool_specs()
            .into_iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing offered spec {name}"));
        assert_eq!(
            found.parameters_json, exp_params,
            "parameters_json drift for {name}"
        );
        assert_eq!(found.description, exp_desc, "description drift for {name}");
    }
}

#[test]
fn b5_terminal_prompt_section_registered_verbatim() {
    assert_eq!(TERMINAL_PROMPT_SECTION, "Use a terminal session only when work needs persistent terminal state or interactive stdin; prefer shell/read/write/edit for bounded one-shot operations. Track every terminal session id and close sessions that no longer matter. An inferred_idle or timeout result does not prove the foreground command exited.", "pty section text");
    assert_eq!(
        DSH_TOOL_SECTIONS.len(),
        13,
        "13 sections after B6 adds tool:subagent and tool:workflow"
    );
    assert!(DSH_TOOL_SECTIONS.contains(&TERMINAL_PROMPT_SECTION));
}

#[test]
fn b5_read_only_and_describe_call_match_dsh_surface() {
    for name in [
        "terminal_read",
        "terminal_list",
        "load_workspace_dependencies",
    ] {
        assert!(is_read_only(name), "{name} must be read-only");
    }
    for name in [
        "str_replace_editor",
        "terminal_open",
        "terminal_send",
        "terminal_signal",
        "terminal_close",
    ] {
        assert!(!is_read_only(name), "{name} must not be read-only");
    }
    assert_eq!(
        describe_call(
            "str_replace_editor",
            r#"{"command":"view","path":"/tmp/a.rs"}"#
        ),
        "/tmp/a.rs"
    );
    assert_eq!(
        describe_call("terminal_open", r#"{"type":"shell"}"#),
        "shell"
    );
    assert_eq!(
        describe_call("terminal_open", r#"{"type":"shell","name":"gdb"}"#),
        "gdb"
    );
    assert_eq!(
        describe_call("terminal_send", r#"{"sessionId":"pty-3","text":"ls"}"#),
        "pty-3"
    );
    assert_eq!(
        describe_call("terminal_read", r#"{"sessionId":"pty-4"}"#),
        "pty-4"
    );
    assert_eq!(describe_call("load_workspace_dependencies", "{}"), "");
}

#[test]
fn b5_one_of_validator_emits_exact_dsh_violations() {
    let schema: serde_json::Value =
        serde_json::from_str(EXPECTED_STR_REPLACE_EDITOR_PARAMS).expect("expected schema parses");
    let order = [
        "command",
        "path",
        "file_text",
        "insert_line",
        "new_str",
        "old_str",
        "view_range",
    ];
    let v1 = serde_json::json!({"command":"view","path":"/x","file_text":123,"insert_line":"a"});
    let err1 = validate_tool_args(&schema, &v1, &order, None).expect_err("file_text 123 rejected");
    assert_eq!(
        err1,
        "invalid arguments: \"file_text\" must match exactly one oneOf branch (matched 0); \"insert_line\" must match exactly one oneOf branch (matched 0)"
    );
    let v2 = serde_json::json!({"command":"view","path":"/x","view_range":[1.5,"a"]});
    assert_eq!(
        validate_tool_args(&schema, &v2, &order, None).expect_err("view_range bad branch"),
        "invalid arguments: \"view_range\" must match exactly one oneOf branch (matched 0)"
    );
    let ok = serde_json::json!({"command":"view","path":"/x","view_range":null,"file_text":null});
    assert_eq!(validate_tool_args(&schema, &ok, &order, None), Ok(()));

    let dispatched = super::execute_tool(
        "str_replace_editor",
        r#"{"command":"view","path":"/x","file_text":123}"#,
        None,
    );
    assert_eq!(
        dispatched,
        Err(
            "invalid arguments: \"file_text\" must match exactly one oneOf branch (matched 0)"
                .to_string()
        )
    );
    let sig = super::execute_tool(
        "terminal_signal",
        r#"{"sessionId":"pty-1","signal":"SIGUSR1"}"#,
        None,
    );
    assert_eq!(
        sig,
        Err("invalid arguments: \"signal\" must be one of [\"SIGINT\",\"SIGTERM\",\"SIGKILL\",\"SIGTSTP\",\"SIGHUP\"]".to_string())
    );
    let send = super::execute_tool("terminal_send", r#"{"sessionId":"x","submit":"yes"}"#, None);
    assert_eq!(
        send,
        Err(
            "invalid arguments: missing required property \"text\"; \"submit\" must be a boolean"
                .to_string()
        )
    );
    let open = super::execute_tool("terminal_open", "{}", None);
    assert_eq!(
        open,
        Err("invalid arguments: missing required property \"type\"".to_string())
    );
}

//! Exact node-dumped schemas and descriptions for the six `terminal_*` tools.

use tessari_chat_core::engines::ToolSpec;

pub(crate) const TERMINAL_OPEN_PARAMS: &str = r#"{"type":"object","properties":{"type":{"type":"string","description":"Registered terminal backend type, usually \"shell\"."},"name":{"type":"string","description":"Optional owner-local display name such as \"main\" or \"gdb\"."},"cwd":{"type":"string","description":"Initial working directory, relative to the Session current directory when not absolute."}},"required":["type"]}"#;
pub(crate) const TERMINAL_OPEN_DESC: &str = "Create a persistent, owner-isolated terminal session from a registered backend type. Use this for shell or REPL state that must survive across tool calls.";
pub(crate) const TERMINAL_SEND_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id returned by terminal_open or terminal_list."},"text":{"type":"string","description":"UTF-8 text to write to the terminal."},"submit":{"type":"boolean","description":"Submit Enter after text (default true). Set false for control characters or incomplete REPL input."},"run_in_background":{"type":"boolean","description":"Return a job id immediately; collect with job_output or stop with job_kill."}},"required":["sessionId","text"]}"#;
pub(crate) const TERMINAL_SEND_DESC: &str = "Send text to a persistent terminal. By default Enter is submitted and the call waits for a prompt, stdin wait, output silence, timeout, or session exit. Background mode returns a job id for job_output/job_kill.";
pub(crate) const TERMINAL_READ_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id."},"offset":{"type":"number","description":"Newest-relative line offset (default 0)."},"count":{"type":"number","description":"Requested line count (default 500; backend caps apply)."}},"required":["sessionId"]}"#;
pub(crate) const TERMINAL_READ_DESC: &str =
    "Read a bounded page of retained output from a persistent terminal without sending input.";
pub(crate) const TERMINAL_SIGNAL_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id."},"signal":{"type":"string","description":"Signal to deliver. Shell-targeted SIGKILL is rejected; use terminal_close.","enum":["SIGINT","SIGTERM","SIGKILL","SIGTSTP","SIGHUP"]}},"required":["sessionId","signal"]}"#;
pub(crate) const TERMINAL_SIGNAL_DESC: &str =
    "Send an allowed signal to the current foreground process group of a persistent terminal.";
pub(crate) const TERMINAL_CLOSE_PARAMS: &str = r#"{"type":"object","properties":{"sessionId":{"type":"string","description":"Terminal session id."}},"required":["sessionId"]}"#;
pub(crate) const TERMINAL_CLOSE_DESC: &str =
    "Close one persistent terminal and wait until its captured owned process tree is gone.";
pub(crate) const TERMINAL_LIST_PARAMS: &str = r#"{"type":"object","properties":{}}"#;
pub(crate) const TERMINAL_LIST_DESC: &str =
    "List persistent terminal sessions owned by the current agent.";

pub fn terminal_tool_specs() -> Vec<ToolSpec> {
    [
        ("terminal_open", TERMINAL_OPEN_DESC, TERMINAL_OPEN_PARAMS),
        ("terminal_send", TERMINAL_SEND_DESC, TERMINAL_SEND_PARAMS),
        ("terminal_read", TERMINAL_READ_DESC, TERMINAL_READ_PARAMS),
        (
            "terminal_signal",
            TERMINAL_SIGNAL_DESC,
            TERMINAL_SIGNAL_PARAMS,
        ),
        ("terminal_close", TERMINAL_CLOSE_DESC, TERMINAL_CLOSE_PARAMS),
        ("terminal_list", TERMINAL_LIST_DESC, TERMINAL_LIST_PARAMS),
    ]
    .into_iter()
    .map(|(name, description, parameters_json)| ToolSpec {
        name: name.to_string(),
        description: description.to_string(),
        parameters_json: parameters_json.to_string(),
    })
    .collect()
}

pub(crate) fn terminal_schema_and_order(
    name: &str,
) -> Option<(&'static str, &'static [&'static str])> {
    match name {
        "terminal_open" => Some((TERMINAL_OPEN_PARAMS, &["type", "name", "cwd"])),
        "terminal_send" => Some((
            TERMINAL_SEND_PARAMS,
            &["sessionId", "text", "submit", "run_in_background"],
        )),
        "terminal_read" => Some((TERMINAL_READ_PARAMS, &["sessionId", "offset", "count"])),
        "terminal_signal" => Some((TERMINAL_SIGNAL_PARAMS, &["sessionId", "signal"])),
        "terminal_close" => Some((TERMINAL_CLOSE_PARAMS, &["sessionId"])),
        "terminal_list" => Some((TERMINAL_LIST_PARAMS, &[])),
        _ => None,
    }
}

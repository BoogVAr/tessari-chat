use tessari_chat_types::{McpAuthMode, McpTransport};

use crate::mcp_state::{
    status_marker, summarize_mcp_rows, McpFormDraft, McpPageMsg, McpPageState, McpServerRowData,
    MCP_EMPTY_STATE_TEXT,
};

fn row(id: &str, name: &str, label: &str) -> McpServerRowData {
    McpServerRowData {
        id: id.to_string(),
        name: name.to_string(),
        status_label: label.to_string(),
        status_line: label.to_string(),
        ..Default::default()
    }
}

#[test]
fn mcp_page_initial_load_and_masked_rows_populate_list() {
    let mut st = McpPageState::default();
    assert!(st.servers.is_empty());
    assert!(!st.loaded_once);
    st.update(McpPageMsg::Loading);
    assert!(st.loading);
    let mut r = row("s1", "alpha", "Disabled");
    r.env.insert("TOKEN".to_string(), "****".to_string());
    st.update(McpPageMsg::Loaded(vec![r.clone()]));
    assert!(!st.loading);
    assert!(st.loaded_once);
    assert_eq!(st.servers, vec![r]);
    assert!(st.servers[0].env.values().all(|v| v == "****"));
}

#[test]
fn mcp_page_import_failure_sets_import_error_and_preserves_list_and_input() {
    let mut st = McpPageState {
        servers: vec![row("s1", "existing", "Disabled")],
        loaded_once: true,
        import_text: "{\"mcpServers\": bad".to_string(),
        ..Default::default()
    };
    st.update(McpPageMsg::ImportStarted);
    assert!(st.busy);
    assert_eq!(st.import_error, None);
    let before = st.servers.clone();
    let input_before = st.import_text.clone();
    st.update(McpPageMsg::ImportFailed(
        "mcpServers.foo.url: url must be a valid http:// or https:// URL".to_string(),
    ));
    assert!(!st.busy);
    assert_eq!(
        st.import_error.as_deref(),
        Some("mcpServers.foo.url: url must be a valid http:// or https:// URL")
    );
    assert_eq!(st.servers, before, "failed import must not change list");
    assert_eq!(
        st.import_text, input_before,
        "failed import must keep paste"
    );

    st.update(McpPageMsg::ImportSucceeded(vec![
        row("s1", "existing", "Disabled"),
        row("s2", "new-one", "Disabled"),
    ]));
    assert_eq!(st.import_error, None);
    assert_eq!(st.servers.len(), 2);
    assert!(st.import_text.is_empty());
}

#[test]
fn mcp_page_delete_requires_pending_confirmation() {
    let mut st = McpPageState {
        servers: vec![row("srv-1", "keep-me", "Disabled")],
        loaded_once: true,
        ..Default::default()
    };
    assert_eq!(st.confirm_delete_target(), None);
    st.update(McpPageMsg::DeleteRequested("srv-1".to_string()));
    assert_eq!(st.pending_delete.as_deref(), Some("srv-1"));
    assert_eq!(
        st.servers.len(),
        1,
        "DeleteRequested alone must not remove row"
    );
    assert_eq!(st.confirm_delete_target(), Some("srv-1".to_string()));

    st.update(McpPageMsg::DeleteCancelled);
    assert_eq!(st.pending_delete, None);
    assert_eq!(st.confirm_delete_target(), None);

    st.update(McpPageMsg::DeleteRequested("srv-1".to_string()));
    st.update(McpPageMsg::Deleted("srv-1".to_string()));
    assert!(st.servers.is_empty());
    assert_eq!(st.pending_delete, None);
}

#[test]
fn mcp_page_edit_starts_with_empty_masked_secrets_and_secret_unchanged() {
    let mut r = row("srv-9", "sec-server", "Disabled");
    r.env.insert("EXTRA".to_string(), "****".to_string());
    r.env.insert("API_KEY".to_string(), "****".to_string());
    r.headers
        .insert("Authorization".to_string(), "****".to_string());
    r.has_client_secret = true;
    r.auth_mode = McpAuthMode::OAuth;
    r.client_id = Some("cid-1".to_string());

    let mut st = McpPageState {
        servers: vec![r.clone()],
        ..Default::default()
    };
    st.update(McpPageMsg::EditStarted(Box::new(r)));
    assert!(st.form_open);
    assert_eq!(st.form.editing_id.as_deref(), Some("srv-9"));
    assert_eq!(st.form.name, "sec-server");
    assert!(st.form.client_secret.is_empty());
    assert!(st.form.has_client_secret);
    assert!(st.form.secret_unchanged);
    for line in st.form.env_text.lines() {
        assert!(line.ends_with('='), "env value must load empty: {line}");
    }
    assert!(st.form.env_text.contains("API_KEY="));
    assert!(st.form.env_text.contains("EXTRA="));
    for line in st.form.headers_text.lines() {
        assert!(line.ends_with(": "), "header value must load empty: {line}");
    }
    assert!(st.form.headers_text.contains("Authorization: "));

    st.update(McpPageMsg::SecretEdited("API_KEY=brand-new\n".to_string()));
    assert!(!st.form.secret_unchanged);
    assert_eq!(st.form.env_text, "API_KEY=brand-new\n");
}

#[test]
fn mcp_page_form_validation_names_field_and_never_echoes_secret_value() {
    let f = McpFormDraft {
        name: "ok-name".to_string(),
        command: "/usr/bin/python3".to_string(),
        ..Default::default()
    };
    assert_eq!(f.validate(), Ok(()), "valid stdio form must pass");

    let bad_name = McpFormDraft {
        name: "  ".to_string(),
        ..f.clone()
    };
    assert!(bad_name.validate().is_err());
    let f = McpFormDraft {
        name: String::new(),
        ..f.clone()
    };
    let e = f.validate().expect_err("empty name refused");
    assert!(e.to_lowercase().contains("name"));

    let bad_cmd = McpFormDraft {
        name: "n".to_string(),
        ..Default::default()
    };
    let e = bad_cmd.validate().expect_err("missing command refused");
    assert!(e.contains("Command"), "expected Command error, got {e}");

    let bad_url = McpFormDraft {
        name: "u".to_string(),
        transport: McpTransport::Http,
        url: "not-a-url-with-SECRETTOKEN".to_string(),
        ..Default::default()
    };
    let e = bad_url.validate().expect_err("bad url refused");
    assert!(e.contains("URL"), "expected URL error, got {e}");
    assert!(!e.contains("SECRETTOKEN"), "url error echoed secret: {e}");

    let bad_env = McpFormDraft {
        name: "n".to_string(),
        command: "echo".to_string(),
        env_text: "GOOD=1\nBROKENSECRETLINE\n".to_string(),
        ..Default::default()
    };
    let e = bad_env.validate().expect_err("bad env line refused");
    assert!(e.contains("Environment"), "expected Environment error: {e}");
    assert!(
        !e.contains("BROKENSECRETLINE"),
        "env error leaked secret: {e}"
    );

    let bad_hdr = McpFormDraft {
        name: "n".to_string(),
        command: "echo".to_string(),
        headers_text: "NoColonSecretHeader".to_string(),
        ..Default::default()
    };
    let e = bad_hdr.validate().expect_err("bad header line refused");
    assert!(e.contains("Headers"), "expected Headers error: {e}");
    assert!(!e.contains("NoColonSecretHeader"));

    for bad_port in ["0", "70000", "abc"] {
        let f = McpFormDraft {
            name: "n".to_string(),
            command: "echo".to_string(),
            callback_port: bad_port.to_string(),
            ..Default::default()
        };
        let e = f.validate().expect_err("bad callback port refused");
        assert!(e.contains("Callback port"), "got {e}");
    }
    let f = McpFormDraft {
        name: "n".to_string(),
        command: "echo".to_string(),
        timeout_ms: "0".to_string(),
        ..Default::default()
    };
    assert!(f.validate().is_err());
    let ok_f = McpFormDraft {
        timeout_ms: "30000".to_string(),
        ..f
    };
    assert_eq!(ok_f.validate(), Ok(()));
}

#[test]
fn mcp_form_default_new_server_disabled_and_empty_secret() {
    let f = McpFormDraft::default();
    assert!(!f.enabled, "new server must default to disabled");
    assert_eq!(f.transport, McpTransport::Stdio);
    assert_eq!(f.auth_mode, McpAuthMode::None);
    assert_eq!(f.protocol, "auto");
    assert!(f.client_secret.is_empty());
    assert!(!f.secret_unchanged);
    assert!(f.editing_id.is_none());
}

#[test]
fn mcp_summarize_rows_and_empty_copy_and_ascii_markers() {
    let rows = vec![
        row("1", "a", "Connected"),
        row("2", "b", "Connected"),
        row("3", "c", "Needs auth"),
        row("4", "d", "Failed"),
        row("5", "e", "Disabled"),
        row("6", "f", "Disabled"),
        row("7", "g", "Disabled"),
    ];
    assert_eq!(
        summarize_mcp_rows(&rows),
        "MCP status: Connected: 2 Needs auth: 1 Failed: 1 Disabled: 3"
    );
    let empty = summarize_mcp_rows(&[]);
    for needle in ["Connected: 0", "Needs auth: 0", "Failed: 0", "Disabled: 0"] {
        assert!(empty.contains(needle), "missing {needle} in {empty}");
    }
    assert_eq!(status_marker("Connected"), "[*]");
    assert_eq!(status_marker("Needs auth"), "[!]");
    assert_eq!(status_marker("Failed"), "[x]");
    assert_eq!(status_marker("Disabled"), "[-]");
    for label in [
        "Connected",
        "Needs auth",
        "Failed",
        "Disabled",
        "Connecting",
    ] {
        assert!(status_marker(label).is_ascii());
    }
    assert_eq!(
        MCP_EMPTY_STATE_TEXT,
        "No MCP servers configured. Add a stdio command or remote URL, or paste mcpServers JSON."
    );
    assert_eq!(crate::mcp_state::MCP_UI_SECRET_MASK, "****");
}

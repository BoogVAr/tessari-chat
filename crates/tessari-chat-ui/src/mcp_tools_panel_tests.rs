use std::collections::BTreeSet;

use crate::mcp_tools_panel::{McpToolPanelMsg, McpToolPanelState};

fn set_of(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn mcp_tool_panel_open_load_toggle_and_summary() {
    let mut s = McpToolPanelState::default();
    assert!(s.open_for.is_none() && !s.loading);

    s.apply(McpToolPanelMsg::Opened("srv-a".to_string()));
    assert_eq!(s.open_for.as_deref(), Some("srv-a"));
    assert!(s.loading && s.tools.is_empty());

    s.apply(McpToolPanelMsg::Loaded {
        server_id: "srv-a".to_string(),
        tools: vec!["a".to_string(), "b".to_string(), "c".to_string()],
        disabled: set_of(&["b"]),
    });
    assert!(!s.loading, "Loaded clears loading flag");
    assert_eq!(s.enabled_count(), 2);
    assert!(s.is_tool_enabled("a") && !s.is_tool_enabled("b") && s.is_tool_enabled("c"));
    assert_eq!(s.summary_text(), "2 of 3 tools enabled");

    s.apply(McpToolPanelMsg::DisabledUpdated {
        server_id: "srv-a".to_string(),
        disabled: set_of(&[]),
    });
    assert_eq!(s.summary_text(), "3 of 3 tools enabled");
    assert_eq!(s.enabled_count(), 3);

    s.apply(McpToolPanelMsg::DisabledUpdated {
        server_id: "srv-a".to_string(),
        disabled: set_of(&["a", "b", "c"]),
    });
    assert_eq!(s.summary_text(), "0 of 3 tools enabled");
    assert_eq!(s.enabled_count(), 0);

    s.apply(McpToolPanelMsg::Closed);
    assert!(s.open_for.is_none() && s.tools.is_empty());
}

#[test]
fn mcp_tool_panel_ignores_stale_async_load_for_other_server() {
    let mut s = McpToolPanelState::default();
    s.apply(McpToolPanelMsg::Opened("srv-B".to_string()));
    // Late reply for previously closed server A must be ignored.
    s.apply(McpToolPanelMsg::Loaded {
        server_id: "srv-A".to_string(),
        tools: vec!["wrong".to_string()],
        disabled: BTreeSet::new(),
    });
    assert!(
        s.tools.is_empty(),
        "stale load for other server cannot overwrite open panel"
    );
    assert_eq!(s.open_for.as_deref(), Some("srv-B"));
    assert!(s.loading, "stale load does not clear current loading flag");

    s.apply(McpToolPanelMsg::DisabledUpdated {
        server_id: "srv-A".to_string(),
        disabled: set_of(&["x"]),
    });
    assert!(s.disabled.is_empty(), "stale DisabledUpdated ignored");

    s.apply(McpToolPanelMsg::Failed("load failed".to_string()));
    assert_eq!(s.error.as_deref(), Some("load failed"));
    assert!(!s.loading, "Failed clears loading flag");
}

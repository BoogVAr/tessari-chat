use std::collections::BTreeSet;

use super::mcp_tool_prefs::McpToolPrefs;

#[test]
fn mcp_tool_prefs_set_unset_and_isolation() {
    let mut p = McpToolPrefs::default();
    assert!(!p.is_disabled("srv-a", "echo"));
    p.set_tool_enabled("srv-a", "echo", false);
    assert!(p.is_disabled("srv-a", "echo"), "echo disabled for srv-a");
    assert!(!p.is_disabled("srv-a", "other"), "other tool stays enabled");
    assert!(
        !p.is_disabled("srv-b", "echo"),
        "srv-b not affected by srv-a"
    );

    // Idempotent disable twice keeps single entry.
    p.set_tool_enabled("srv-a", "echo", false);
    assert_eq!(p.disabled_for_server("srv-a").len(), 1);

    // Re-enable removes only that tool.
    p.set_tool_enabled("srv-a", "echo", true);
    assert!(!p.is_disabled("srv-a", "echo"));
    assert!(p.disabled_for_server("srv-a").is_empty());
    assert!(
        !p.disabled.contains_key("srv-a"),
        "empty server set pruned from map"
    );
}

#[test]
fn mcp_tool_prefs_set_all_tools_bulk_and_serde_roundtrip() {
    let mut p = McpToolPrefs::default();
    let tools = vec!["t1".to_string(), "t2".to_string(), "t3".to_string()];
    p.set_all_tools("srv-a", &tools, false);
    assert_eq!(p.disabled_for_server("srv-a").len(), 3);
    assert!(tools.iter().all(|t| p.is_disabled("srv-a", t)));

    p.set_all_tools("srv-a", &["t2".to_string()], true);
    assert!(p.is_disabled("srv-a", "t1") && p.is_disabled("srv-a", "t3"));
    assert!(
        !p.is_disabled("srv-a", "t2"),
        "partial enable removes listed tool only"
    );

    p.set_all_tools("srv-a", &tools, true);
    assert!(p.disabled_for_server("srv-a").is_empty());

    p.set_tool_enabled("srv-a", "only", false);
    let json = serde_json::to_string(&p).unwrap_or_else(|e| panic!("ser: {e}"));
    let back: McpToolPrefs = serde_json::from_str(&json).unwrap_or_else(|e| panic!("de: {e}"));
    assert_eq!(back, p, "McpToolPrefs serde JSON round-trip exact");
    let expected_disabled: BTreeSet<String> = ["only".to_string()].into_iter().collect();
    assert_eq!(back.disabled_for_server("srv-a"), expected_disabled);
}

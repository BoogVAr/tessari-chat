use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext};
use tessari_chat_types::McpTransport;

use super::*;
use crate::mcp_state::McpServerRowData;
use crate::views::test_store::FakeStore;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn click_selector(vtc: &mut VisualTestContext, selector: &str) {
    let leaked: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let b = vtc.debug_bounds(leaked);
    assert!(b.is_some(), "expected debug selector '{selector}' rendered");
    if let Some(bounds) = b {
        vtc.simulate_click(bounds.center(), gpui::Modifiers::default());
        vtc.run_until_parked();
        draw_now(vtc);
    }
}

fn mount_servers_with_tools(
    cx: &mut TestAppContext,
) -> (Entity<RootView>, &mut VisualTestContext, Arc<FakeStore>) {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::default());
    let row = McpServerRowData {
        id: "srv-off".to_string(),
        name: "srv-off".to_string(),
        transport: McpTransport::Stdio,
        command: Some("/bin/echo".to_string()),
        enabled: true,
        status_label: "Connected".to_string(),
        status_line: "Connected".to_string(),
        ..Default::default()
    };
    if let Ok(mut rows) = store.mcp_rows.lock() {
        rows.push(row);
    }
    if let Ok(mut map) = store.mcp_cached_tool_map.lock() {
        map.insert(
            "srv-off".to_string(),
            vec!["t1".to_string(), "t2".to_string(), "t3".to_string()],
        );
    }
    let (view, vtc) = cx.add_window_view({
        let s = store.clone();
        move |window, cx| RootView::new(s, window, cx)
    });
    vtc.run_until_parked();
    view.update(vtc, |v, cx| v.open_mcp_page(cx));
    vtc.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(3600.0)));
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc, store)
}

#[gpui::test]
fn mcp_tools_panel_opens_toggles_all_on_off_and_persists_without_spawning(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount_servers_with_tools(cx);
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.open_for.clone()),
        None,
        "panel closed initially"
    );
    click_selector(vtc, "mcp-card-tools-srv-off");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.open_for.clone()),
        Some("srv-off".to_string()),
        "Tools click opens panel for srv-off"
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.summary_text()),
        "3 of 3 tools enabled"
    );
    assert!(vtc.debug_bounds("mcp-tool-panel-srv-off").is_some());
    assert!(vtc.debug_bounds("mcp-tool-count-srv-off").is_some());

    click_selector(vtc, "mcp-tool-toggle-1");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.summary_text()),
        "2 of 3 tools enabled",
        "t2 toggled off"
    );
    assert!(view.read_with(vtc, |v, _| !v.mcp_tool_panel.is_tool_enabled("t2")));
    let dis = store
        .mcp_tool_disabled_map
        .lock()
        .map(|m| m.clone())
        .unwrap_or_default();
    assert!(dis
        .get("srv-off")
        .map(|s| s.contains("t2"))
        .unwrap_or(false));

    click_selector(vtc, "mcp-tool-all-off");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.summary_text()),
        "0 of 3 tools enabled"
    );

    click_selector(vtc, "mcp-tool-all-on");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.summary_text()),
        "3 of 3 tools enabled"
    );
    assert!(
        store
            .mcp_tool_disabled_map
            .lock()
            .map(|m| m.is_empty())
            .unwrap_or(false),
        "all-on prunes empty server disabled entry"
    );

    click_selector(vtc, "mcp-tool-toggle-0");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.summary_text()),
        "2 of 3 tools enabled"
    );
    click_selector(vtc, "mcp-card-tools-srv-off");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.open_for.clone()),
        None,
        "second Tools click closes panel"
    );
    assert!(vtc.debug_bounds("mcp-tool-panel-srv-off").is_none());

    click_selector(vtc, "mcp-card-tools-srv-off");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_tool_panel.summary_text()),
        "2 of 3 tools enabled",
        "reopen reloads persisted disabled set from store"
    );
    assert!(view.read_with(vtc, |v, _| !v.mcp_tool_panel.is_tool_enabled("t1")));
    assert!(
        store
            .mcp_test_calls
            .lock()
            .map(|c| c.is_empty())
            .unwrap_or(false),
        "opening and toggling tools must never trigger healthcheck or server spawn"
    );
}

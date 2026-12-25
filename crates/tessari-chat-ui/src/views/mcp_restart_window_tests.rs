//! Headless window regression tests: MCP installed/enabled rows survive restart in UI
//! and Market Add activates immediately in one click.

use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::app::{Message, NavSection, SettingsScreen};
use crate::mcp_market::McpPageTab;
use crate::mcp_state::McpServerRowData;
use crate::views::test_store::FakeStore;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn persisted_row(id: &str, name: &str) -> McpServerRowData {
    McpServerRowData {
        id: id.to_string(),
        name: name.to_string(),
        transport: tessari_chat_types::McpTransport::Http,
        url: Some("http://127.0.0.1:9/mcp".to_string()),
        enabled: true,
        status_label: "Connected".to_string(),
        status_line: "Connected (2 tools, 5 ms)".to_string(),
        ..McpServerRowData::default()
    }
}

fn mount(
    cx: &mut TestAppContext,
    initial: Vec<McpServerRowData>,
) -> (Entity<RootView>, &mut VisualTestContext, Arc<FakeStore>) {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::default());
    if let Ok(mut rows) = store.mcp_rows.lock() {
        *rows = initial;
    }
    let (view, vtc) = cx.add_window_view({
        let s = store.clone();
        move |window, cx| RootView::new(s, window, cx)
    });
    vtc.run_until_parked();
    vtc.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(3600.0)));
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc, store)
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

#[gpui::test]
fn fresh_root_view_loads_persisted_mcp_rows_on_startup(cx: &mut TestAppContext) {
    let (view, vtc, _store) = mount(cx, vec![persisted_row("srv-restored", "cloudflare-docs")]);
    let (loaded_once, servers) = view.read_with(vtc, |v, _| {
        (v.state.mcp.loaded_once, v.state.mcp.servers.clone())
    });
    assert!(
        loaded_once && servers.len() == 1 && servers[0].id == "srv-restored",
        "fresh RootView must load persisted MCP rows on startup, got loaded_once={loaded_once} len={}",
        servers.len()
    );
}

#[gpui::test]
fn normal_settings_mcp_navigation_loads_servers_and_market_added_badge(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount(cx, Vec::new());
    let pre_len = view.read_with(vtc, |v, _| v.state.mcp.servers.len());
    assert_eq!(pre_len, 0, "precondition: UI cache starts empty");

    if let Ok(mut rows) = store.mcp_rows.lock() {
        *rows = vec![persisted_row("srv-restored", "cloudflare-docs")];
    }
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(NavSection::Settings), cx);
        v.dispatch(Message::SetSettingsScreen(SettingsScreen::Mcp), cx);
    });
    vtc.run_until_parked();
    draw_now(vtc);

    assert!(
        vtc.debug_bounds("mcp-empty-state").is_none(),
        "Servers tab must not show empty state when DB has installed MCP rows"
    );
    assert!(
        vtc.debug_bounds("mcp-row-srv-restored").is_some(),
        "Servers tab must render persisted MCP server card after normal navigation"
    );

    click_selector(vtc, "mcp-tab-Market");
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.mcp.market.tab),
        McpPageTab::Market
    );
    assert!(
        vtc.debug_bounds("mcp-market-added-cloudflare-docs")
            .is_some(),
        "Market card must show Added state from persisted DB rows"
    );
    assert!(
        vtc.debug_bounds("mcp-market-add-cloudflare-docs").is_none(),
        "already-installed Market card must not render Add again"
    );
}

#[gpui::test]
fn market_add_activates_immediately_in_one_click_without_second_enable(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount(cx, Vec::new());
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(NavSection::Settings), cx);
        v.dispatch(Message::SetSettingsScreen(SettingsScreen::Mcp), cx);
    });
    vtc.run_until_parked();
    draw_now(vtc);
    click_selector(vtc, "mcp-tab-Market");

    click_selector(vtc, "mcp-market-add-cloudflare-docs");

    let saved_enabled = store
        .mcp_saved_forms
        .lock()
        .map(|s| s.iter().map(|f| f.enabled).collect::<Vec<_>>())
        .unwrap_or_default();
    assert_eq!(
        saved_enabled,
        vec![true],
        "Market Add must save enabled=true in one click, not a disabled draft"
    );
    let row_enabled = view.read_with(vtc, |v, _| {
        v.state
            .mcp
            .servers
            .iter()
            .find(|r| r.name == "cloudflare-docs")
            .map(|r| r.enabled)
    });
    assert_eq!(
        row_enabled,
        Some(true),
        "Market Add row must be enabled right after Add"
    );
    assert!(
        vtc.debug_bounds("mcp-market-added-cloudflare-docs")
            .is_some(),
        "Market card immediately shows Added state after one-click install"
    );
}

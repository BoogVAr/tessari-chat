//! Headless GPUI window tests for Server page (`More` -> `Server`).

use std::sync::Arc;

use gpui::{px, Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::app::Message;
use crate::server_state::{
    ActivityRowStatus, RequestRowData, ServerSettingsData, ServerSnippetsData, ServerTab,
};
use crate::views::test_store::FakeStore;

fn mount_server(cx: &mut TestAppContext) -> (Entity<RootView>, &mut VisualTestContext) {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::default());
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    (view, vtc)
}

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn sample_rows_snapshot() -> crate::server_state::ServerSnapshot {
    let row = |seq: u64, status: ActivityRowStatus, model: &str| RequestRowData {
        seq,
        endpoint: "messages".to_string(),
        client: "127.0.0.1".to_string(),
        model: model.to_string(),
        status,
        started_millis: 1000,
        latency_ms: 80,
        ttft_ms: Some(12),
        prompt_tokens: 10,
        completion_tokens: 5,
        prompt_preview: format!("prompt {seq}"),
        reply_preview: "answer".to_string(),
        error: if status == ActivityRowStatus::Error {
            Some("failure detail".to_string())
        } else {
            None
        },
    };
    let settings = ServerSettingsData {
        port: 50321,
        ..Default::default()
    };
    crate::server_state::ServerSnapshot {
        status: crate::server_state::ServerStatusData {
            running: true,
            port: 50321,
            base_url: "http://127.0.0.1:50321/v1".to_string(),
            bare_url: "http://127.0.0.1:50321".to_string(),
            model_id: Some("loaded-m".to_string()),
            ..Default::default()
        },
        settings,
        stats: Default::default(),
        rows: vec![
            row(2, ActivityRowStatus::Done, "m-ok"),
            row(1, ActivityRowStatus::Error, "m-bad"),
        ],
        snippets: ServerSnippetsData {
            chat_completions: "curl c1".into(),
            responses: "curl r1".into(),
            anthropic: "curl a1".into(),
        },
        context_window: Some(16384),
    }
}

#[gpui::test]
fn server_page_nav_and_all_four_tabs_draw_cleanly(cx: &mut TestAppContext) {
    let (view, vtc) = mount_server(cx);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::ToggleSidebarMore, cx);
    });
    assert!(view.read_with(vtc, |v, _| v.state.sidebar_more_open));
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Server), cx);
    });
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.nav),
        crate::app::NavSection::Server
    );
    assert!(!view.read_with(vtc, |v, _| v.state.sidebar_more_open));
    draw_now(vtc);

    for tab in [
        ServerTab::Activity,
        ServerTab::Configuration,
        ServerTab::AgentsTools,
        ServerTab::Overview,
    ] {
        view.update(vtc, |v, cx| {
            v.dispatch(Message::SelectServerTab(tab), cx);
        });
        draw_now(vtc);
        assert_eq!(view.read_with(vtc, |v, _| v.state.server.tab), tab);
    }

    view.update(vtc, |v, cx| {
        v.dispatch(Message::SetServerConnectModal(true), cx);
        v.dispatch(
            Message::ServerConnectTabChanged(crate::server_state::ConnectTab::Responses),
            cx,
        );
    });
    draw_now(vtc);
    view.update(vtc, |v, cx| {
        v.dispatch(
            Message::ServerConnectTabChanged(crate::server_state::ConnectTab::Anthropic),
            cx,
        );
    });
    draw_now(vtc);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::SetServerConnectModal(false), cx);
    });
    draw_now(vtc);
}

#[gpui::test]
fn server_tab_strip_has_vertical_gap_above_content(cx: &mut TestAppContext) {
    let (view, vtc) = mount_server(cx);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Server), cx);
    });
    draw_now(vtc);

    for (tab, content_selector) in [
        (ServerTab::Overview, "server-overview-content"),
        (ServerTab::Activity, "server-activity-content"),
        (ServerTab::Configuration, "server-config-content"),
        (ServerTab::AgentsTools, "server-agents-content"),
    ] {
        view.update(vtc, |v, cx| {
            v.dispatch(Message::SelectServerTab(tab), cx);
        });
        draw_now(vtc);
        let tabs = vtc
            .debug_bounds("server-tab-strip")
            .expect("tab strip rendered bounds");
        let content = vtc
            .debug_bounds(content_selector)
            .expect("tab content rendered bounds");
        let gap = content.origin.y - tabs.bottom();
        assert!(
            (px(16.0)..=px(24.0)).contains(&gap),
            "{tab:?}: expected 16..=24px vertical gap below tabs, measured {gap:?} (tabs bottom {:?}, content top {:?})",
            tabs.bottom(),
            content.origin.y,
        );
    }
}

#[gpui::test]
fn server_generate_key_button_produces_tc_api_key_format(cx: &mut TestAppContext) {
    let (view, vtc) = mount_server(cx);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Server), cx);
        v.dispatch(Message::SelectServerTab(ServerTab::Configuration), cx);
    });
    draw_now(vtc);
    let bounds = vtc
        .debug_bounds("server-generate-key-btn")
        .expect("generate key button rendered bounds");
    let center = gpui::point(
        bounds.origin.x + bounds.size.width / 2.0,
        bounds.origin.y + bounds.size.height / 2.0,
    );
    vtc.simulate_click(center, gpui::Modifiers::default());
    vtc.run_until_parked();
    draw_now(vtc);

    let draft = view.read_with(vtc, |v, _| v.state.server.draft_key.clone());
    assert!(
        draft.starts_with("tc-api-key-"),
        "generated server API key must start with tc-api-key-, got {draft}"
    );
    let suffix = draft.trim_start_matches("tc-api-key-");
    assert_eq!(suffix.len(), 36, "uuid v4 length expected: {draft}");
    for (idx, ch) in suffix.char_indices() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            assert_eq!(ch, '-', "uuid hyphen at {idx}: {draft}");
        } else {
            assert!(ch.is_ascii_hexdigit(), "hex digit expected: {draft}");
        }
    }

    let k1 = super::server_config::generate_server_api_key();
    let k2 = super::server_config::generate_server_api_key();
    assert!(k1.starts_with("tc-api-key-") && k2.starts_with("tc-api-key-"));
    assert_ne!(k1, k2, "successive generated keys must be distinct");
}

#[gpui::test]
fn server_snapshot_populates_inputs_and_search_subscription_filters_rows(cx: &mut TestAppContext) {
    let (view, vtc) = mount_server(cx);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Server), cx);
        v.dispatch(Message::SelectServerTab(ServerTab::Activity), cx);
        v.dispatch(
            Message::ServerSnapshotLoaded {
                seq: 100,
                snapshot: Box::new(sample_rows_snapshot()),
            },
            cx,
        );
    });
    draw_now(vtc);
    draw_now(vtc);

    let port_text = view.read_with(vtc, |v, cx| {
        v.server_port_input.read(cx).value().to_string()
    });
    assert_eq!(
        port_text, "50321",
        "snapshot settings sync into port InputState"
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.server.draft_port.clone()),
        "50321"
    );

    let search_input = view.read_with(vtc, |v, _| v.server_search_input.clone());
    vtc.update(|window, cx| {
        search_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    });
    let wh = vtc.update(|window, _cx| window.window_handle());
    vtc.cx.simulate_keystrokes(wh, "m - b a d");
    vtc.run_until_parked();
    draw_now(vtc);
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.server.query.clone()),
        "m-bad",
        "typed query reaches AppState"
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v
            .state
            .server
            .filtered_rows()
            .iter()
            .map(|r| r.seq)
            .collect::<Vec<_>>()),
        vec![1],
        "search input subscription filters Activity rows to error row 1"
    );

    view.update(vtc, |v, cx| {
        v.dispatch(Message::SelectServerTab(ServerTab::Configuration), cx)
    });
    draw_now(vtc);
    let port_input = view.read_with(vtc, |v, _| v.server_port_input.clone());
    vtc.update(|window, cx| {
        port_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    });
    vtc.cx.simulate_keystrokes(wh, "4 9 9 9 9");
    vtc.run_until_parked();
    draw_now(vtc);
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.server.draft_port.clone()),
        "49999",
        "typed port reaches draft"
    );
    assert!(
        view.read_with(vtc, |v, _| v.state.server.dirty_config),
        "typing into port marks draft dirty"
    );
}

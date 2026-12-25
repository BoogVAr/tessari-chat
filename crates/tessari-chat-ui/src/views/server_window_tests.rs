//! Headless GPUI window tests for Server page (`More` -> `Server`).

use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext};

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

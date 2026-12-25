//! Headless GPUI window tests for Agents & tools grid, Review modal and Guide modal.

use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::app::Message;
use crate::server_integrations_state::IntegrationToolDto;
use crate::views::test_store::FakeStore;

fn tool_dto(id: &str, name: &str, configurable: bool, connected: bool) -> IntegrationToolDto {
    IntegrationToolDto {
        id: id.to_string(),
        name: name.to_string(),
        tagline: format!("{name} tagline"),
        kind: "coding".to_string(),
        docs_url: "https://docs.anthropic.com/en/docs/claude-code".to_string(),
        configurable,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: id != "claude-code",
        detected: false,
        connected,
        steps: vec!["Step one".to_string(), "Step two".to_string()],
        guide_snippet: "base_url = http://127.0.0.1:48731/v1".to_string(),
    }
}

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn agents_grid_review_conflict_and_guide_modals_render(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::default());
    let (view, vtc): (Entity<RootView>, &mut VisualTestContext) =
        cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();

    view.update(vtc, |v, cx| {
        v.state.nav = crate::app::NavSection::Server;
        v.dispatch(
            Message::SelectServerTab(crate::server_state::ServerTab::AgentsTools),
            cx,
        );
        v.dispatch(
            Message::ServerIntegrationsLoaded(vec![
                tool_dto("claude-code", "Claude Code", true, false),
                tool_dto("codex", "Codex CLI", true, true),
                tool_dto("goose", "Goose", false, false),
            ]),
            cx,
        );
    });
    draw_now(vtc);
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.server.filtered_integrations().len()),
        3
    );

    view.update(vtc, |v, cx| {
        v.dispatch(
            Message::ServerToolCardClicked("claude-code".to_string()),
            cx,
        );
    });
    draw_now(vtc);
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.server.review_tool_id.clone()),
        Some("claude-code".to_string())
    );
    view.update(vtc, |v, cx| {
        v.dispatch(
            Message::ServerReviewConflict(Some("non-local URL present".to_string())),
            cx,
        );
    });
    draw_now(vtc);
    assert!(view.read_with(vtc, |v, _| v.state.server.review_conflict.is_some()));
    view.update(vtc, |v, cx| {
        v.dispatch(Message::ServerCloseToolModals, cx);
    });
    draw_now(vtc);

    view.update(vtc, |v, cx| {
        v.dispatch(Message::ServerToolCardClicked("codex".to_string()), cx);
    });
    draw_now(vtc);
    view.update(vtc, |v, cx| {
        v.dispatch(Message::ServerCloseToolModals, cx);
    });
    draw_now(vtc);

    view.update(vtc, |v, cx| {
        v.dispatch(Message::ServerToolCardClicked("goose".to_string()), cx);
    });
    draw_now(vtc);
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.server.guide_tool_id.clone()),
        Some("goose".to_string())
    );
    view.update(vtc, |v, cx| {
        v.dispatch(Message::ServerCloseToolModals, cx);
    });
    draw_now(vtc);
}

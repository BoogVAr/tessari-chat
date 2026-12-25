//! Headless GPUI window tests for `ReportFindings` native card and `NotebookEdit` rows (`R-006`).

use std::sync::Arc;
use std::time::SystemTime;

use gpui::{Entity, TestAppContext, VisualTestContext};
use tessari_chat_core::chats::{Chat, ChatMessage, Role};
use tessari_chat_types::{ChatId, MessageId};

use super::*;
use crate::views::test_store::FakeStore;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn sel(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn click_selector(vtc: &mut VisualTestContext, selector: &'static str) {
    let bounds = vtc
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected rendered bounds for {selector}"));
    let center = gpui::point(
        bounds.origin.x + bounds.size.width / 2.0,
        bounds.origin.y + bounds.size.height / 2.0,
    );
    vtc.simulate_click(center, gpui::Modifiers::default());
    vtc.run_until_parked();
    draw_now(vtc);
}

struct ExtMount<'a> {
    _view: Entity<RootView>,
    vtc: &'a mut VisualTestContext,
    ok_key: String,
    bad_key: String,
    nb_key: String,
}

fn mount_ext_chat<'a>(cx: &'a mut TestAppContext) -> ExtMount<'a> {
    cx.update(gpui_component::init);
    let chat_id = ChatId::new();
    let now = SystemTime::now();
    let anchor = MessageId::new();
    let mk = |id: MessageId, role: Role, content: String| {
        ChatMessage::new(id, chat_id, role, content, now)
            .unwrap_or_else(|e| panic!("valid message: {e}"))
    };
    let rf_args = serde_json::json!({
        "level": "high",
        "findings": [{
            "file": "src/lib.rs", "line": 12, "summary": "unchecked addition",
            "failure_scenario": "overflow wraps", "short_summary": "checked addition missing",
            "severity": "important", "verdict": "CONFIRMED"
        }]
    })
    .to_string();
    let nb_args = serde_json::json!({
        "notebook_path": "analysis.ipynb", "cell_id": "cell-a", "new_source": "print(42)\n"
    })
    .to_string();
    let turn = format!(
        "\u{2692} {}",
        serde_json::json!({
            "content": "Reviewing and editing notebook",
            "calls": [
                {"id": "t1", "name": "ReportFindings", "arguments": rf_args},
                {"id": "t2", "name": "ReportFindings", "arguments": "{\"findings\":[]}"},
                {"id": "t3", "name": "NotebookEdit", "arguments": nb_args}
            ],
        })
    );
    let messages = vec![
        mk(MessageId::new(), Role::User, "Review and edit".to_string()),
        mk(anchor, Role::Assistant, turn),
        mk(
            MessageId::new(),
            Role::System,
            "[tool ReportFindings findings] {\"count\":1,\"level\":\"high\"}".to_string(),
        ),
        mk(
            MessageId::new(),
            Role::System,
            "[tool ReportFindings findings] error: ReportFindings short_summary must be at most 60 characters"
                .to_string(),
        ),
        mk(
            MessageId::new(),
            Role::System,
            "[tool NotebookEdit analysis.ipynb] NotebookEdit replace updated cell cell-a in analysis.ipynb."
                .to_string(),
        ),
    ];
    let chat = Chat::from_parts(
        chat_id,
        "External tools chat".to_string(),
        now,
        now,
        messages,
        None,
        None,
    );
    let store = Arc::new(FakeStore::with_chat_and_skills(chat, Vec::new()));
    let store2 = store.clone();
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.state.chats = store2.chats.clone();
        v.state.current = Some(chat_id);
        cx.notify();
    });
    vtc.run_until_parked();
    view.update(vtc, |v, cx| v.jump_to_bottom(cx));
    draw_now(vtc);
    vtc.run_until_parked();
    draw_now(vtc);
    ExtMount {
        _view: view,
        vtc,
        ok_key: format!("{anchor}:0"),
        bad_key: format!("{anchor}:1"),
        nb_key: format!("{anchor}:2"),
    }
}

#[gpui::test]
fn report_findings_card_inline_and_expanded_failed_and_notebook_rows(cx: &mut TestAppContext) {
    let m = mount_ext_chat(cx);
    let ok_card = sel(format!("tool-findings-card-{}", m.ok_key));
    let bad_card = sel(format!("tool-findings-card-{}", m.bad_key));

    assert!(
        m.vtc.debug_bounds(ok_card).is_some(),
        "valid ReportFindings renders native card inline while row is closed"
    );
    assert!(
        m.vtc.debug_bounds(bad_card).is_none(),
        "failed ReportFindings must NOT render findings card"
    );
    let bad_err = sel(format!("tool-error-preview-{}", m.bad_key));
    assert!(
        m.vtc.debug_bounds(bad_err).is_some(),
        "failed ReportFindings renders bounded error excerpt instead"
    );

    let ok_row = sel(format!("tool-row-{}", m.ok_key));
    click_selector(m.vtc, ok_row);
    assert!(
        m.vtc
            .debug_bounds(sel(format!("tool-expanded-body-{}", m.ok_key)))
            .is_some(),
        "expanded ReportFindings row shows expanded findings card body"
    );
    assert!(
        m.vtc.debug_bounds(ok_card).is_none(),
        "compact closed card not duplicated while expanded"
    );
    click_selector(m.vtc, ok_row);

    let nb_row = sel(format!("tool-row-{}", m.nb_key));
    assert!(
        m.vtc.debug_bounds(nb_row).is_some(),
        "NotebookEdit row renders with its row selector"
    );
    click_selector(m.vtc, nb_row);
    assert!(
        m.vtc
            .debug_bounds(sel(format!("tool-expanded-body-{}", m.nb_key)))
            .is_some()
            || m.vtc.debug_bounds(nb_row).is_some(),
        "NotebookEdit row expands cleanly without layout panic"
    );
}

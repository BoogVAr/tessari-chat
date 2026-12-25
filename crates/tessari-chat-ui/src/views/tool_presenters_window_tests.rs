//! Headless GPUI window tests for per-family tool presenter cards (`R-006`).

use std::sync::Arc;
use std::time::SystemTime;

use gpui::{px, Entity, TestAppContext, VisualTestContext};
use tessari_chat_core::chats::{Chat, ChatMessage, Role};
use tessari_chat_types::{ChatId, MessageId};

use super::*;
use crate::tool_blocks::{build_turn_blocks, TurnBlock};
use crate::views::test_store::FakeStore;

struct PresenterFixture {
    chat: Chat,
    todo_key: String,
    bash_key: String,
}

fn build_fixture() -> PresenterFixture {
    let chat_id = ChatId::new();
    let now = SystemTime::now();
    let first_assistant = MessageId::new();
    let anchor = MessageId::new();

    let make_msg = |id: MessageId, role: Role, content: String| {
        ChatMessage::new(id, chat_id, role, content, now).expect("valid test message")
    };
    let first_turn = format!(
        "\u{2692} {}",
        serde_json::json!({
            "content": "Searching first",
            "calls": [{"id": "g0", "name": "grep", "arguments": "{\"pattern\":\"foo\"}"}],
        })
    );
    let last_turn = format!(
        "\u{2692} {}",
        serde_json::json!({
            "content": "Running checks and summarizing",
            "calls": [
                {"id": "c1", "name": "todo_write", "arguments": "{\"todos\":[{\"content\":\"Plan step\",\"status\":\"completed\"},{\"content\":\"Run tests\",\"status\":\"in_progress\"}]}"},
                {"id": "c2", "name": "bash", "arguments": "{\"command\":\"cargo test\",\"description\":\"Run tests\"}"},
                {"id": "c3", "name": "web_search", "arguments": "{\"queries\":[\"gpui table\"]}"},
                {"id": "c4", "name": "present", "arguments": "{\"files\":[{\"path\":\"report.md\",\"description\":\"Summary report\"}]}"}
            ],
        })
    );
    let web_output = "Search results\n\nSources:\n- [GPUI docs](https://gpui.rs/guide) - docs (2026)\n- [Zed blog](https://zed.dev/blog) - blog (2026)\n";
    let messages = vec![
        make_msg(
            MessageId::new(),
            Role::User,
            "Please check and report".to_string(),
        ),
        make_msg(first_assistant, Role::Assistant, first_turn),
        make_msg(
            MessageId::new(),
            Role::System,
            "[tool grep foo] match one\nmatch two".to_string(),
        ),
        make_msg(anchor, Role::Assistant, last_turn),
        make_msg(
            MessageId::new(),
            Role::System,
            "[tool todo_write todo] Updated 2 todos".to_string(),
        ),
        make_msg(
            MessageId::new(),
            Role::System,
            "[tool bash cargo test] error: test failed\nfailure detail line\nexit code 101"
                .to_string(),
        ),
        make_msg(
            MessageId::new(),
            Role::System,
            format!("[tool web_search gpui] {web_output}"),
        ),
        make_msg(
            MessageId::new(),
            Role::System,
            "[tool present report.md] Presented 1 file".to_string(),
        ),
    ];
    let chat = Chat::from_parts(
        chat_id,
        "Presenter fixture".to_string(),
        now,
        now,
        messages,
        None,
        None,
    );
    PresenterFixture {
        chat,
        todo_key: format!("{anchor}:0"),
        bash_key: format!("{anchor}:1"),
    }
}

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn mount_fixture(
    cx: &mut TestAppContext,
    fixture: PresenterFixture,
) -> (Entity<RootView>, &mut VisualTestContext) {
    cx.update(gpui_component::init);
    let chat = fixture.chat.clone();
    let chat_id = chat.id();
    let store = Arc::new(FakeStore::with_chat_and_skills(chat, Vec::new()));
    let store_for_state = store.clone();
    let store_in_view = store;
    let (view, vtc) =
        cx.add_window_view(move |window, cx| RootView::new(store_in_view, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.state.chats = store_for_state.chats.clone();
        v.state.current = Some(chat_id);
        cx.notify();
    });
    vtc.run_until_parked();
    view.update(vtc, |v, cx| v.jump_to_bottom(cx));
    draw_now(vtc);
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc)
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

#[gpui::test]
fn failed_closed_row_renders_bounded_error_and_group_not_duplicated(cx: &mut TestAppContext) {
    let fixture = build_fixture();
    let blocks = build_turn_blocks(fixture.chat.messages());
    let group = blocks
        .iter()
        .rev()
        .filter_map(|b| match b {
            TurnBlock::ToolGroup(g) => Some(g),
            _ => None,
        })
        .next()
        .cloned()
        .expect("last tool group present");
    assert_eq!(group.failed_count, 1);
    assert_eq!(group.summary.matches("1 failed").count(), 1);
    assert_eq!(crate::tool_presenters::group_status_text(&group), "");

    let (_view, vtc) = mount_fixture(cx, fixture);

    let error_sel = sel(format!("tool-error-preview-{}", group.calls[1].key));
    let error_bounds = vtc
        .debug_bounds(error_sel)
        .expect("failed closed row renders bounded error excerpt");
    assert!(
        error_bounds.size.height <= px(80.0),
        "error excerpt must be bounded in height, got {:?}",
        error_bounds.size.height
    );
    let todo_sel = sel(format!("tool-checklist-{}", group.calls[0].key));
    assert!(
        vtc.debug_bounds(todo_sel).is_some(),
        "closed todo_write row shows compact checklist card"
    );
    let web_sel = sel(format!("tool-sources-{}", group.calls[2].key));
    assert!(
        vtc.debug_bounds(web_sel).is_some(),
        "closed web_search row shows compact sources list"
    );

    let group_sel = sel(format!("tool-group-{}", group.anchor));
    click_selector(vtc, group_sel);
    let row_sel = sel(format!("tool-row-{}", group.calls[0].key));
    assert!(
        vtc.debug_bounds(row_sel).is_none(),
        "clicking group header collapses open group rows"
    );
    click_selector(vtc, group_sel);
    assert!(
        vtc.debug_bounds(row_sel).is_some(),
        "clicking group header again reopens group rows"
    );
}

#[gpui::test]
fn real_row_click_toggles_expanded_body_and_copy_control(cx: &mut TestAppContext) {
    let fixture = build_fixture();
    let bash_key = fixture.bash_key.clone();
    let todo_key = fixture.todo_key.clone();
    let (view, vtc) = mount_fixture(cx, fixture);

    assert!(!view.read_with(vtc, |v, _| v.state.tool_row_open.contains(&bash_key)));
    click_selector(vtc, sel(format!("tool-row-{bash_key}")));
    assert!(view.read_with(vtc, |v, _| v.state.tool_row_open.contains(&bash_key)));
    assert!(
        vtc.debug_bounds(sel(format!("tcopy-{bash_key}"))).is_some(),
        "expanded failed row keeps Copy tool output control"
    );

    click_selector(vtc, sel(format!("tool-row-{todo_key}")));
    assert!(view.read_with(vtc, |v, _| v.state.tool_row_open.contains(&todo_key)));
    assert!(
        vtc.debug_bounds(sel(format!("tool-expanded-body-{todo_key}")))
            .is_some(),
        "expanded todo_write row renders typed checklist body"
    );
}

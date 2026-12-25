use std::sync::Arc;

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use gpui_component::input::InputState;
use tessari_chat_types::McpTransport;

use super::*;
use crate::app::{Message, NavSection, SettingsScreen};
use crate::mcp_kv::KvKind;
use crate::mcp_state::McpPageMsg;
use crate::views::test_store::FakeStore;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn window_handle(vtc: &mut VisualTestContext) -> gpui::AnyWindowHandle {
    vtc.update(|window, _cx| window.window_handle())
}

fn click_selector(vtc: &mut VisualTestContext, selector: &str) {
    let leaked: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let b = vtc.debug_bounds(leaked);
    assert!(b.is_some(), "expected selector '{selector}' rendered");
    if let Some(bounds) = b {
        vtc.simulate_click(bounds.center(), gpui::Modifiers::default());
        vtc.run_until_parked();
        draw_now(vtc);
    }
}

fn type_into(entity: &Entity<InputState>, vtc: &mut VisualTestContext, keys: &str) {
    let fh = entity.read_with(vtc, |e, cx| e.focus_handle(cx));
    vtc.update(|window, cx| fh.focus(window, cx));
    let wh = window_handle(vtc);
    vtc.cx.simulate_keystrokes(wh, keys);
    vtc.run_until_parked();
}

fn mount_form(
    cx: &mut TestAppContext,
) -> (Entity<RootView>, &mut VisualTestContext, Arc<FakeStore>) {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::default());
    let (view, vtc) = cx.add_window_view({
        let s = store.clone();
        move |window, cx| RootView::new(s, window, cx)
    });
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(NavSection::Settings), cx);
        v.dispatch(Message::SetSettingsScreen(SettingsScreen::Mcp), cx);
        v.dispatch(Message::McpPage(McpPageMsg::AddNew), cx);
    });
    vtc.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(3600.0)));
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc, store)
}

#[gpui::test]
fn mcp_kv_env_rows_add_type_remove_raw_toggle_and_save(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount_form(cx);
    assert!(
        vtc.debug_bounds("mcp-kv-add-env").is_some(),
        "+ Add variable button rendered"
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_kv_rows.row_count(KvKind::Env)),
        0
    );

    click_selector(vtc, "mcp-kv-add-env");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_kv_rows.row_count(KvKind::Env)),
        1
    );
    assert!(vtc.debug_bounds("mcp-kv-row-env-0").is_some());

    let (k0, v0) = view
        .read_with(vtc, |v, _| v.mcp_kv_rows.row_entities(KvKind::Env, 0))
        .unwrap_or_else(|| panic!("row 0 entities"));
    type_into(&k0, vtc, "A P I K E Y");
    type_into(&v0, vtc, "v a l 1");
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.mcp.form.env_text.clone()),
        "APIKEY=val1",
        "typing into row key/value updates form.env_text"
    );

    click_selector(vtc, "mcp-kv-add-env");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_kv_rows.row_count(KvKind::Env)),
        2
    );
    let (k1, v1) = view
        .read_with(vtc, |v, _| v.mcp_kv_rows.row_entities(KvKind::Env, 1))
        .unwrap_or_else(|| panic!("row 1 entities"));
    type_into(&k1, vtc, "F O O");
    type_into(&v1, vtc, "b a r");
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.mcp.form.env_text.clone()),
        "APIKEY=val1\nFOO=bar"
    );

    // Remove row 0 leaves only FOO=bar.
    click_selector(vtc, "mcp-kv-remove-env-0");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_kv_rows.row_count(KvKind::Env)),
        1
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.mcp.form.env_text.clone()),
        "FOO=bar"
    );

    // Raw editor toggle reveals raw textarea with same env_text.
    assert!(!view.read_with(vtc, |v, _| v.mcp_kv_rows.env_raw_open));
    click_selector(vtc, "mcp-env-raw-toggle");
    assert!(view.read_with(vtc, |v, _| v.mcp_kv_rows.env_raw_open));

    let name_e = view.read_with(vtc, |v, _| v.mcp_inputs.name.clone());
    type_into(&name_e, vtc, "k v - s r v");
    let cmd_e = view.read_with(vtc, |v, _| v.mcp_inputs.command.clone());
    type_into(&cmd_e, vtc, "/ b i n / e c h o");

    view.update(vtc, |v, cx| v.submit_mcp_form(cx));
    vtc.run_until_parked();
    let saved = store
        .mcp_saved_forms
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    assert_eq!(saved.len(), 1, "form saved via real bridge path");
    assert_eq!(saved[0].env_text, "FOO=bar");
    assert_eq!(saved[0].name, "kv-srv");
    assert_eq!(saved[0].command, "/bin/echo");
}

#[gpui::test]
fn mcp_kv_headers_rows_and_edit_loads_blank_secret_values(cx: &mut TestAppContext) {
    let (view, vtc, _store) = mount_form(cx);
    view.update(vtc, |v, cx| {
        v.dispatch(
            Message::McpPage(McpPageMsg::TransportChanged(McpTransport::Http)),
            cx,
        );
    });
    draw_now(vtc);
    assert!(vtc.debug_bounds("mcp-kv-add-headers").is_some());

    click_selector(vtc, "mcp-kv-add-headers");
    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_kv_rows.row_count(KvKind::Headers)),
        1
    );
    let (hk, hv) = view
        .read_with(vtc, |v, _| v.mcp_kv_rows.row_entities(KvKind::Headers, 0))
        .unwrap_or_else(|| panic!("header row 0"));
    type_into(&hk, vtc, "A u t h o r i z a t i o n");
    type_into(&hv, vtc, "B e a r e r space x - 1");
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.mcp.form.headers_text.clone()),
        "Authorization: Bearer x-1"
    );

    // Edit an existing server with masked secrets: keys load, values load EMPTY (never "****").
    let mut env = std::collections::BTreeMap::new();
    env.insert("API_KEY".to_string(), "****".to_string());
    let mut headers = std::collections::BTreeMap::new();
    headers.insert("X-Auth".to_string(), "****".to_string());
    let existing = crate::mcp_state::McpServerRowData {
        id: "row-x".to_string(),
        name: "existing".to_string(),
        transport: McpTransport::Stdio,
        command: Some("/bin/echo".to_string()),
        env,
        headers,
        status_label: "Disabled".to_string(),
        status_line: "Disabled".to_string(),
        ..Default::default()
    };
    view.update(vtc, |v, cx| {
        v.dispatch(
            Message::McpPage(McpPageMsg::TransportChanged(McpTransport::Stdio)),
            cx,
        );
        v.dispatch(
            Message::McpPage(McpPageMsg::EditStarted(Box::new(existing))),
            cx,
        );
    });
    vtc.run_until_parked();
    draw_now(vtc);

    assert_eq!(
        view.read_with(vtc, |v, _| v.mcp_kv_rows.row_count(KvKind::Env)),
        1
    );
    let (ek, ev) = view
        .read_with(vtc, |v, _| v.mcp_kv_rows.row_entities(KvKind::Env, 0))
        .unwrap_or_else(|| panic!("edit env row 0"));
    let (kv, vv) = view.read_with(vtc, |_, cx| {
        (
            ek.read(cx).value().to_string(),
            ev.read(cx).value().to_string(),
        )
    });
    assert_eq!(kv, "API_KEY");
    assert_eq!(vv, "", "masked value must load blank, never ****");
    assert_eq!(
        view.read_with(vtc, |v, _| v.state.mcp.form.env_text.clone()),
        "API_KEY="
    );
}

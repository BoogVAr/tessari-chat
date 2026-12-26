//! W12 GPUI window tests: plugin folder install/link via native directory dialog.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{point, px, size, Modifiers, TestAppContext, VisualTestContext};

use super::plugins_window_store::PluginsWindowStore;
use super::root::ChatStore;
use super::RootView;
use crate::app::{Message, NavSection, SettingsScreen};
use crate::plugin_state::{PluginOverviewData, PluginsTab};
use crate::views::test_store;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn has_bounds(vtc: &mut VisualTestContext, selector: &str) -> bool {
    vtc.debug_bounds(Box::leak(selector.to_string().into_boxed_str()))
        .is_some()
}

fn click_selector(vtc: &mut VisualTestContext, selector: &str) {
    let b = vtc
        .debug_bounds(Box::leak(selector.to_string().into_boxed_str()))
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"));
    let pos = point(
        b.origin.x + b.size.width / 2.0,
        b.origin.y + b.size.height / 2.0,
    );
    vtc.simulate_click(pos, Modifiers::default());
    vtc.run_until_parked();
    draw_now(vtc);
}

fn mount_plugins(
    cx: &mut TestAppContext,
    overview: PluginOverviewData,
) -> (
    gpui::Entity<RootView>,
    &mut VisualTestContext,
    Arc<PluginsWindowStore>,
) {
    cx.update(gpui_component::init);
    let chat = test_store::sample_chat(2);
    let store = Arc::new(PluginsWindowStore::new(chat, overview));
    let dyn_store: Arc<dyn ChatStore> = store.clone();
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(dyn_store, window, cx));
    vtc.run_until_parked();
    vtc.simulate_resize(size(px(1300.0), px(950.0)));
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(NavSection::Settings), cx);
        v.dispatch(Message::SetSettingsScreen(SettingsScreen::Plugins), cx);
    });
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc, store)
}

fn calls_of(store: &PluginsWindowStore) -> Vec<String> {
    store.calls.lock().map(|c| c.clone()).unwrap_or_default()
}

#[gpui::test]
fn w12_add_folder_cards_use_picker_buttons_not_text_fields(cx: &mut TestAppContext) {
    let (_view, vtc, _store) = mount_plugins(cx, PluginOverviewData::default());
    click_selector(vtc, "plugins-tab-add");

    assert!(
        !has_bounds(vtc, "plugins-install-folder-input"),
        "install copy card must not render a path text input"
    );
    assert!(
        !has_bounds(vtc, "plugins-external-folder-input"),
        "link external card must not render a path text input"
    );
    assert!(
        has_bounds(vtc, "plugins-install-folder-choose-btn"),
        "install copy card renders Choose folder button"
    );
    assert!(
        has_bounds(vtc, "plugins-external-folder-choose-btn"),
        "link external card renders Choose folder button"
    );
    assert!(
        has_bounds(vtc, "plugins-install-folder-selected"),
        "install copy card shows selected folder row"
    );
    assert!(
        has_bounds(vtc, "plugins-external-folder-selected"),
        "link external card shows selected folder row"
    );
    assert!(
        has_bounds(vtc, "plugins-git-url-input"),
        "control arm: git clone method still keeps URL input"
    );
}

#[gpui::test]
fn w12_install_folder_dialog_dispatches_picked_path(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount_plugins(cx, PluginOverviewData::default());
    click_selector(vtc, "plugins-tab-add");
    assert!(has_bounds(vtc, "plugins-install-folder-choose-btn"));

    click_selector(vtc, "plugins-install-folder-choose-btn");
    assert!(
        vtc.did_prompt_for_paths(),
        "Choose folder button must open native path prompt"
    );
    let dir_opts = Cell::new(false);
    vtc.simulate_path_prompt_response(|opts| {
        dir_opts.set(!opts.files && opts.directories && !opts.multiple);
        Some(vec![PathBuf::from("/tmp/w12-picked-install")])
    });
    assert!(
        dir_opts.get(),
        "prompt options must be single-directory only (files=false, directories=true, multiple=false)"
    );
    vtc.run_until_parked();
    draw_now(vtc);

    click_selector(vtc, "plugins-install-folder-btn");
    vtc.run_until_parked();
    let calls = calls_of(&store);
    assert!(
        calls
            .iter()
            .any(|c| c == "install_folder:/tmp/w12-picked-install"),
        "picked folder dispatched to install_folder store call: {calls:?}"
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v.plugins_tab),
        PluginsTab::Installed,
        "successful install switches to Installed tab"
    );
}

#[gpui::test]
fn w12_link_external_dialog_dispatches_picked_path(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount_plugins(cx, PluginOverviewData::default());
    click_selector(vtc, "plugins-tab-add");
    assert!(has_bounds(vtc, "plugins-external-folder-choose-btn"));

    click_selector(vtc, "plugins-external-folder-choose-btn");
    assert!(
        vtc.did_prompt_for_paths(),
        "link Choose folder opens native prompt"
    );
    let dir_opts = Cell::new(false);
    vtc.simulate_path_prompt_response(|opts| {
        dir_opts.set(!opts.files && opts.directories && !opts.multiple);
        Some(vec![PathBuf::from("/tmp/w12-picked-link")])
    });
    assert!(dir_opts.get(), "link prompt requests directories only");
    vtc.run_until_parked();
    draw_now(vtc);

    click_selector(vtc, "plugins-link-external-btn");
    vtc.run_until_parked();
    let calls = calls_of(&store);
    assert!(
        calls
            .iter()
            .any(|c| c == "register_external:/tmp/w12-picked-link"),
        "picked folder dispatched to register_external store call: {calls:?}"
    );
    assert_eq!(
        view.read_with(vtc, |v, _| v.plugins_tab),
        PluginsTab::Installed
    );
}

#[gpui::test]
fn w12_cancelled_dialog_and_empty_confirm_never_dispatch(cx: &mut TestAppContext) {
    let (view, vtc, store) = mount_plugins(cx, PluginOverviewData::default());
    click_selector(vtc, "plugins-tab-add");
    assert!(has_bounds(vtc, "plugins-install-folder-choose-btn"));

    click_selector(vtc, "plugins-install-folder-choose-btn");
    assert!(vtc.did_prompt_for_paths());
    vtc.simulate_path_prompt_response(|_| None);
    vtc.run_until_parked();
    assert!(
        !calls_of(&store)
            .iter()
            .any(|c| c.starts_with("install_folder:")),
        "cancelled dialog dispatches nothing"
    );
    assert!(
        view.read_with(vtc, |v, _| v.plugins_error.is_none()),
        "cancelled dialog is not an error"
    );

    click_selector(vtc, "plugins-install-folder-btn");
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(
        !calls_of(&store)
            .iter()
            .any(|c| c.starts_with("install_folder:")),
        "empty install confirm dispatches no install call"
    );
    assert!(
        view.read_with(vtc, |v, _| v.plugins_error.is_some())
            && has_bounds(vtc, "plugins-error-banner"),
        "empty install confirm surfaces non-color error banner"
    );

    click_selector(vtc, "plugins-link-external-btn");
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(
        !calls_of(&store)
            .iter()
            .any(|c| c.starts_with("register_external:")),
        "empty link confirm dispatches no register_external call"
    );
    assert!(
        view.read_with(vtc, |v, _| v.plugins_error.is_some())
            && has_bounds(vtc, "plugins-error-banner"),
        "empty link confirm surfaces non-color error banner"
    );
}

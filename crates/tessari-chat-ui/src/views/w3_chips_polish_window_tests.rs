//! W3 TDD RED tests: icon chips, owned non-overlapping popovers, polish and Tessari Chat bundle name.

use std::sync::Arc;
use std::time::SystemTime;

use gpui::{TestAppContext, VisualTestContext};
use tessari_chat_core::chats::{Chat, ChatMessage, Role};
use tessari_chat_types::{ChatId, MessageId};

use super::RootView;
use crate::app::Message;
use crate::views::test_store::FakeStore;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn mount(cx: &mut TestAppContext) -> (gpui::Entity<RootView>, &mut VisualTestContext) {
    let now = SystemTime::now();
    let id = ChatId::new();
    let msgs = vec![
        ChatMessage::new(
            MessageId::new(),
            id,
            Role::User,
            "hello folder".to_string(),
            now,
        )
        .expect("user msg"),
        ChatMessage::new(
            MessageId::new(),
            id,
            Role::Assistant,
            "reply".to_string(),
            now,
        )
        .expect("asst msg"),
    ];
    let chat = Chat::from_parts(id, "W3 chat".to_string(), now, now, msgs, None, None);
    let store = Arc::new(FakeStore::with_chat_and_skills(chat, Vec::new()));
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Chats), cx);
        v.dispatch(Message::SelectChat(id), cx);
        v.state.current = Some(id);
    });
    vtc.simulate_resize(gpui::size(gpui::px(1100.0), gpui::px(860.0)));
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc)
}

#[test]
fn w3ux_window_strategy_chip_icon_label_chevron_auto_width_and_menu() {
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = mount(&mut cx);
    let chip = vtc
        .debug_bounds("composer-strategy-chip")
        .expect("strategy chip rendered");
    assert!(
        vtc.debug_bounds("composer-strategy-icon").is_some(),
        "strategy chip has leading SVG icon selector"
    );
    assert!(
        vtc.debug_bounds("composer-strategy-chevron").is_some(),
        "strategy chip has trailing chevron SVG icon"
    );
    let cw = f32::from(chip.size.width);
    assert!(
        cw > 70.0 && cw < 125.0,
        "strategy chip auto-width compact: {cw}"
    );
    for sel in ["composer-strategy-icon", "composer-strategy-chevron"] {
        if let Some(b) = vtc.debug_bounds(sel) {
            assert!(
                f32::from(b.origin.x) >= f32::from(chip.origin.x) - 0.5
                    && f32::from(b.right()) <= f32::from(chip.right()) + 0.5,
                "{sel} inside chip horizontal bounds"
            );
        }
    }
    view.update(vtc, |v, cx| v.strategy_toggle_menu(cx));
    vtc.run_until_parked();
    draw_now(vtc);
    let menu = vtc
        .debug_bounds("strategy-menu")
        .expect("strategy menu open");
    assert!(
        f32::from(menu.size.width) <= 256.0,
        "strategy menu compact width: {}",
        f32::from(menu.size.width)
    );
    assert!(
        f32::from(menu.origin.x) >= f32::from(chip.origin.x) - 1.0,
        "strategy menu left edge tied to its own chip, not shifted over folder bar"
    );
    assert!(
        f32::from(menu.bottom()) <= f32::from(chip.origin.y) + 0.5,
        "menu above chip"
    );
}

#[test]
fn w3ux_window_location_chip_icon_label_chevron_auto_width_and_panel() {
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = mount(&mut cx);
    let chip = vtc
        .debug_bounds("ssh-location-chip")
        .expect("location chip rendered");
    assert!(
        vtc.debug_bounds("ssh-location-icon").is_some(),
        "location icon present"
    );
    assert!(
        vtc.debug_bounds("ssh-location-chevron").is_some(),
        "location chevron icon present"
    );
    let cw = f32::from(chip.size.width);
    assert!(
        cw > 80.0 && cw < 150.0,
        "location chip auto-width compact: {cw}"
    );

    view.update(vtc, |v, cx| v.ssh_toggle_location_picker(cx));
    vtc.run_until_parked();
    draw_now(vtc);
    let panel = vtc
        .debug_bounds("ssh-location-menu")
        .expect("location panel open");
    assert!(
        f32::from(panel.size.width) <= 300.0,
        "location panel narrow enough: {}",
        f32::from(panel.size.width)
    );
    assert!(
        f32::from(panel.right()) <= f32::from(chip.right()) + 1.0,
        "location panel right edge anchored to location chip"
    );
    assert!(
        f32::from(panel.bottom()) <= f32::from(chip.origin.y) + 0.5,
        "panel above chip"
    );
    assert!(
        vtc.debug_bounds("ssh-location-header").is_some(),
        "location panel has clear ownership header label"
    );
}

#[test]
fn w3ux_window_popovers_hide_scroll_to_bottom_and_no_neighbor_overlap() {
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = mount(&mut cx);
    // Precondition: button is rendered when popovers closed (selector non-vacuous).
    assert!(
        vtc.debug_bounds("scroll-to-bottom-btn").is_some(),
        "control: scroll-to-bottom button rendered before opening popovers"
    );

    view.update(vtc, |v, cx| v.strategy_toggle_menu(cx));
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(vtc.debug_bounds("strategy-menu").is_some());
    assert!(
        vtc.debug_bounds("scroll-to-bottom-btn").is_none(),
        "scroll-to-bottom button hidden while strategy popover is open"
    );
    let chip_s = vtc.debug_bounds("composer-strategy-chip").expect("chip s");
    let menu_s = vtc.debug_bounds("strategy-menu").expect("menu s");
    let loc_chip = vtc.debug_bounds("ssh-location-chip").expect("chip loc");
    assert!(
        f32::from(menu_s.right())
            <= f32::from(chip_s.origin.x).min(f32::from(menu_s.right())) + 400.0
            && f32::from(menu_s.right()) <= f32::from(loc_chip.right()) + 0.5,
        "strategy menu does not extend over neighbor location chip"
    );

    view.update(vtc, |v, cx| v.ssh_toggle_location_picker(cx));
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(vtc.debug_bounds("ssh-location-menu").is_some());
    assert!(
        vtc.debug_bounds("scroll-to-bottom-btn").is_none(),
        "scroll-to-bottom button hidden while location popover is open"
    );

    view.update(vtc, |v, cx| v.ssh_toggle_location_picker(cx));
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(
        vtc.debug_bounds("scroll-to-bottom-btn").is_some(),
        "scroll-to-bottom button restored after closing popover"
    );
}

#[test]
fn w3ux_window_download_badge_and_placeholder_sync() {
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = mount(&mut cx);
    view.update(vtc, |v, _| {
        v.state.downloads.clear();
    });
    draw_now(vtc);
    assert!(
        vtc.debug_bounds("downloads-toggle").is_none(),
        "download badge hidden when zero active downloads"
    );

    view.update(vtc, |v, _| {
        v.state.downloads.push(crate::app::ActiveDownload {
            key: "repo/done.gguf".to_string(),
            file_name: "done.gguf".to_string(),
            engine: "llama.cpp".to_string(),
            downloaded: 100,
            total: Some(100),
            started_millis: 1,
            done: true,
        });
    });
    draw_now(vtc);
    assert!(
        vtc.debug_bounds("downloads-toggle").is_none(),
        "download badge hidden when all downloads are done"
    );

    view.update(vtc, |v, _| {
        v.state.downloads.push(crate::app::ActiveDownload {
            key: "repo/live.gguf".to_string(),
            file_name: "live.gguf".to_string(),
            engine: "llama.cpp".to_string(),
            downloaded: 50,
            total: Some(100),
            started_millis: 1,
            done: false,
        });
    });
    draw_now(vtc);
    assert!(
        vtc.debug_bounds("downloads-toggle").is_some(),
        "download badge visible while downloads active (control arm)"
    );

    view.update(vtc, |v, cx| v.dispatch(Message::ModelUnloaded, cx));
    vtc.run_until_parked();
    draw_now(vtc);
    let ph_unloaded = view.read_with(vtc, |v, cx| {
        v.composer.read(cx).presentation().placeholder().to_string()
    });
    assert!(
        ph_unloaded.contains("Load a model"),
        "without model loaded placeholder prompts to load model: {ph_unloaded}"
    );
    view.update(vtc, |v, cx| {
        v.dispatch(Message::ModelLoadFinished("k3.2-flash".to_string()), cx);
    });
    vtc.run_until_parked();
    draw_now(vtc);
    let ph_loaded = view.read_with(vtc, |v, cx| {
        v.composer.read(cx).presentation().placeholder().to_string()
    });
    assert_eq!(
        ph_loaded, "Message the agent...",
        "with model loaded placeholder invites chat message instead of Load a model"
    );
    view.update(vtc, |v, cx| v.dispatch(Message::ModelUnloaded, cx));
    vtc.run_until_parked();
    draw_now(vtc);
    let ph_after_unload = view.read_with(vtc, |v, cx| {
        v.composer.read(cx).presentation().placeholder().to_string()
    });
    assert!(
        ph_after_unload.contains("Load a model"),
        "placeholder reverts on unload: {ph_after_unload}"
    );
}

#[test]
fn w3ux_source_chips_use_svg_icons_and_bundle_named_tessari_chat_app() {
    let s = include_str!("worktree_strategy_view.rs");
    assert!(
        !s.contains(".w(px(108.0))"),
        "strategy chip drops fixed 108px width"
    );
    assert!(
        !s.contains(r#""\u{2304}""#),
        "strategy chip drops text chevron glyph"
    );
    let l = include_str!("ssh_location_view.rs");
    assert!(
        !l.contains(".w(px(136.0))"),
        "location chip drops fixed 136px width"
    );
    assert!(
        !l.contains(".w(px(380.0))"),
        "location panel drops 380px span"
    );
    assert!(
        !l.contains(r#""\u{2304}""#),
        "location chip drops text chevron glyph"
    );
    let sh = include_str!("../../../../deploy/macos/build-app-bundle.sh");
    assert!(
        sh.contains("APP=\"$ROOT/target/Tessari Chat.app\"")
            && !sh.contains("APP=\"$ROOT/target/tessari-chat.app\""),
        "build-app-bundle.sh outputs target/Tessari Chat.app"
    );
}

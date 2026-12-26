//! Headless window tests for composer working-folder chips and anchored popovers.

use std::sync::Arc;

use gpui::{point, px, size, Bounds, Modifiers, TestAppContext, VisualTestContext};

use super::RootView;
use crate::app::Message;
use crate::ssh_state::location_chip_label;
use crate::views::test_store::FakeStore;
use crate::worktree_strategy::chip_label;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn bounds_for(vtc: &mut VisualTestContext, selector: &str) -> Bounds<gpui::Pixels> {
    vtc.debug_bounds(Box::leak(selector.to_string().into_boxed_str()))
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn click_selector(vtc: &mut VisualTestContext, selector: &str) {
    let b = bounds_for(vtc, selector);
    let pos = point(
        b.origin.x + b.size.width / 2.0,
        b.origin.y + b.size.height / 2.0,
    );
    vtc.simulate_click(pos, Modifiers::default());
    vtc.run_until_parked();
    draw_now(vtc);
}

fn overlap_area(a: Bounds<gpui::Pixels>, b: Bounds<gpui::Pixels>) -> f32 {
    let w = f32::from(a.right().min(b.right())) - f32::from(a.origin.x.max(b.origin.x));
    let h = f32::from(a.bottom().min(b.bottom())) - f32::from(a.origin.y.max(b.origin.y));
    if w > 0.0 && h > 0.0 {
        w * h
    } else {
        0.0
    }
}

fn mount(cx: &mut TestAppContext) -> (gpui::Entity<RootView>, &mut VisualTestContext) {
    cx.update(gpui_component::init);
    let chat = crate::views::test_store::sample_chat(1);
    let store = Arc::new(FakeStore::with_chat_and_skills(chat.clone(), Vec::new()));
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(crate::app::NavSection::Chats), cx);
        v.dispatch(Message::ChatsLoaded(vec![chat.clone()]), cx);
        v.dispatch(Message::SelectChat(chat.id()), cx);
    });
    vtc.simulate_resize(size(px(1280.0), px(900.0)));
    vtc.run_until_parked();
    draw_now(vtc);
    (view, vtc)
}

#[test]
fn pure_chip_labels_distinguish_strategy_local_from_location_local() {
    let s = crate::worktree_strategy::StrategyUiState::default();
    let strategy_label = chip_label(&s);
    let location_label = location_chip_label(None, &[]);
    assert_eq!(strategy_label, "Local dir");
    assert_eq!(location_label, "Local machine");
    assert_ne!(strategy_label, location_label);
}

#[gpui::test]
fn strategy_popover_sits_above_its_chip_without_overlap(cx: &mut TestAppContext) {
    let (view, vtc) = mount(cx);
    assert!(vtc.debug_bounds("composer-strategy-chip").is_some());
    assert!(vtc.debug_bounds("ssh-location-chip").is_some());

    click_selector(vtc, "composer-strategy-chip");
    assert!(vtc.debug_bounds("strategy-menu").is_some());

    let chip = bounds_for(vtc, "composer-strategy-chip");
    let menu = bounds_for(vtc, "strategy-menu");
    let input = bounds_for(vtc, "composer-input");
    let send = bounds_for(vtc, "send-conversation");

    assert!(
        f32::from(menu.bottom()) <= f32::from(chip.origin.y) + 0.5,
        "strategy menu bottom {} must be above strategy chip top {}",
        f32::from(menu.bottom()),
        f32::from(chip.origin.y)
    );
    let gap = f32::from(chip.origin.y) - f32::from(menu.bottom());
    assert!(
        gap <= 16.0,
        "strategy menu attached near chip (gap={gap} <= 16px)"
    );
    assert_eq!(
        overlap_area(menu, input),
        0.0,
        "0 overlap with composer input"
    );
    assert_eq!(overlap_area(menu, send), 0.0, "0 overlap with send button");
    assert!(f32::from(menu.origin.y) >= 0.0, "menu top inside window");
    assert!(view.read_with(vtc, |v, _| v.state.composer_menu.is_some()));
}

#[gpui::test]
fn location_panel_sits_above_chip_and_popovers_are_mutually_exclusive(cx: &mut TestAppContext) {
    let (view, vtc) = mount(cx);

    view.update(vtc, |v, cx| v.ssh_toggle_location_picker(cx));
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(view.read_with(vtc, |v, _| v.ssh_ui.picker_open));
    assert!(vtc.debug_bounds("ssh-location-menu").is_some());
    let loc_chip = bounds_for(vtc, "ssh-location-chip");
    let panel = bounds_for(vtc, "ssh-location-menu");
    let input = bounds_for(vtc, "composer-input");
    assert!(
        f32::from(panel.bottom()) <= f32::from(loc_chip.origin.y) + 0.5,
        "location panel bottom {} must be above location chip top {}",
        f32::from(panel.bottom()),
        f32::from(loc_chip.origin.y)
    );
    let gap = f32::from(loc_chip.origin.y) - f32::from(panel.bottom());
    assert!(
        gap <= 16.0,
        "location panel attached near chip (gap={gap} <= 16px)"
    );
    assert_eq!(
        overlap_area(panel, input),
        0.0,
        "0 overlap with composer input"
    );

    // Opening strategy closes SSH location panel.
    click_selector(vtc, "composer-strategy-chip");
    assert!(vtc.debug_bounds("strategy-menu").is_some());
    assert!(
        !view.read_with(vtc, |v, _| v.ssh_ui.picker_open)
            && vtc.debug_bounds("ssh-location-menu").is_none(),
        "SSH location panel closes when strategy menu opens"
    );

    // Opening SSH location panel closes strategy menu.
    view.update(vtc, |v, cx| v.ssh_toggle_location_picker(cx));
    vtc.run_until_parked();
    draw_now(vtc);
    assert!(view.read_with(vtc, |v, _| v.ssh_ui.picker_open));
    assert!(
        vtc.debug_bounds("ssh-location-menu").is_some(),
        "SSH location panel opens"
    );
    assert!(
        vtc.debug_bounds("strategy-menu").is_none()
            && view.read_with(vtc, |v, _| v.state.composer_menu).is_none(),
        "strategy menu closes when SSH location panel opens"
    );
}

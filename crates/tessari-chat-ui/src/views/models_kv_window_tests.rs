//! Headless GPUI window tests for TurboQuant KV chips on the Active Model panel.

use std::sync::Arc;

use gpui::{px, Entity, TestAppContext, VisualTestContext};
use tessari_chat_core::engines::CacheType;

use super::RootView;
use crate::views::test_store::FakeStore;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

struct ChipMount<'a> {
    view: Entity<RootView>,
    vtc: &'a mut VisualTestContext,
}

fn mount_active_model<'a>(cx: &'a mut TestAppContext) -> ChipMount<'a> {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::default());
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    view.update(vtc, |v, cx| {
        v.state.nav = crate::app::NavSection::ActiveModel;
        cx.notify();
    });
    vtc.run_until_parked();
    draw_now(vtc);
    ChipMount { view, vtc }
}

#[gpui::test]
fn turbo3_and_turbo4_kv_chips_render_without_overlap_and_select_on_click(cx: &mut TestAppContext) {
    let m = mount_active_model(cx);
    let b3 = m.vtc.debug_bounds("kv-turbo3");
    let b4 = m.vtc.debug_bounds("kv-turbo4");
    let (b3, b4) = (
        b3.expect("turbo3 chip rendered"),
        b4.expect("turbo4 chip rendered"),
    );
    assert!(b3.size.width > px(0.0) && b4.size.width > px(0.0));
    let b3r = b3.origin.x + b3.size.width;
    let b4r = b4.origin.x + b4.size.width;
    let b3b = b3.origin.y + b3.size.height;
    let b4b = b4.origin.y + b4.size.height;
    let separated =
        b3r <= b4.origin.x || b4r <= b3.origin.x || b3b <= b4.origin.y || b4b <= b3.origin.y;
    assert!(
        separated,
        "turbo3 and turbo4 chip bounds must not overlap: {b3:?} {b4:?}"
    );

    m.view.update(m.vtc, |v, _| {
        v.kv_cache = CacheType::F16;
    });
    m.vtc
        .simulate_click(b3.center(), gpui::Modifiers::default());
    m.vtc.run_until_parked();
    m.view.update(m.vtc, |v, _| {
        assert_eq!(
            v.kv_cache,
            CacheType::Turbo3,
            "turbo3 chip click sets Turbo3 KV"
        );
    });

    m.vtc
        .simulate_click(b4.center(), gpui::Modifiers::default());
    m.vtc.run_until_parked();
    m.view.update(m.vtc, |v, _| {
        assert_eq!(
            v.kv_cache,
            CacheType::Turbo4,
            "turbo4 chip click sets Turbo4 KV"
        );
    });
}

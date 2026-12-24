//! Headless GPUI window regression tests for W-SCROLL2: wheel over a nested
//! inline dropdown menu must not scroll the outer results page in parallel.

use std::sync::Arc;

use gpui::{
    point, px, PlatformInput, Point, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase,
    VisualTestContext,
};

use super::RootView;
use crate::app::{CatalogFileInfo, ModelSearchItem, NavSection};
use crate::model_tabs::{ModelTab, StrataCatalogRow};
use crate::views::test_store::{sample_chat, FakeStore};

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn wheel_at(pos: Point<gpui::Pixels>, delta_y: f32) -> PlatformInput {
    PlatformInput::Scroll(ScrollEvent {
        position: pos,
        delta: ScrollDelta::Pixels(point(px(0.0), px(delta_y))),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    })
}

fn mount_search(cx: &mut TestAppContext) -> (gpui::Entity<RootView>, &mut VisualTestContext) {
    cx.update(gpui_component::init);
    let store = Arc::new(FakeStore::with_chat_and_skills(sample_chat(1), Vec::new()));
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    (view, vtc)
}

fn dispatch_wheels(vtc: &mut VisualTestContext, pos: Point<gpui::Pixels>, delta_y: f32, n: usize) {
    for _ in 0..n {
        vtc.update(|window, cx| {
            window.dispatch_event(wheel_at(pos, delta_y), cx);
        });
        draw_now(vtc);
    }
}

#[gpui::test]
fn strata_variant_menu_wheel_moves_only_inner_scroll(cx: &mut TestAppContext) {
    let (view, vtc) = mount_search(cx);
    view.update(vtc, |v, cx| {
        v.state.nav = NavSection::ModelSearch;
        v.state.catalog_tab = ModelTab::Strata;
        v.state.strata_catalog_loaded = true;
        let mut rows = Vec::new();
        for i in 0u64..16 {
            rows.push(StrataCatalogRow {
                family: "fam-target".to_string(),
                family_title: "Target family".to_string(),
                model: format!("target-q{i}"),
                catalog_id: format!("fam-target-v{i}"),
                about: "target variant".to_string(),
                download_bytes: 1_000_000_000 + i * 10_000_000,
                ram_needed_gb: Some(8.0),
                on_this_pc: "fits".to_string(),
                installed: false,
            });
        }
        for fam in 0..24 {
            rows.push(StrataCatalogRow {
                family: format!("fam-other-{fam}"),
                family_title: format!("Other family {fam}"),
                model: format!("other-{fam}-q0"),
                catalog_id: format!("fam-other-{fam}-v0"),
                about: "other family row padding so outer page overflows viewport".to_string(),
                download_bytes: 2_000_000_000,
                ram_needed_gb: Some(12.0),
                on_this_pc: "fits".to_string(),
                installed: false,
            });
        }
        v.state.strata_catalog = rows;
        v.state.strata_selected_family = Some("fam-target".to_string());
        v.state.strata_variant_choice = Some("fam-target-v0".to_string());
        v.state.strata_variant_menu_open = true;
        cx.notify();
    });
    draw_now(vtc);
    draw_now(vtc);

    let (inner_max, outer_max) = view.read_with(vtc, |v, _| {
        (
            v.strata_variant_scroll.max_offset().y,
            v.catalog_results_scroll.max_offset().y,
        )
    });
    assert!(
        inner_max > px(0.0),
        "inner variant menu must be scrollable (max_offset.y={inner_max:?})"
    );
    assert!(
        outer_max > px(0.0),
        "outer catalog page must be scrollable (max_offset.y={outer_max:?})"
    );

    let inner_bounds = view.read_with(vtc, |v, _| v.strata_variant_scroll.bounds());
    let inner_pt = point(
        inner_bounds.origin.x + px(30.0),
        inner_bounds.origin.y + px(40.0),
    );

    let (inner0, outer0) = view.read_with(vtc, |v, _| {
        (
            v.strata_variant_scroll.offset().y,
            v.catalog_results_scroll.offset().y,
        )
    });
    dispatch_wheels(vtc, inner_pt, -60.0, 4);

    let (inner1, outer1) = view.read_with(vtc, |v, _| {
        (
            v.strata_variant_scroll.offset().y,
            v.catalog_results_scroll.offset().y,
        )
    });
    assert_eq!(
        inner1,
        inner0 - px(240.0),
        "inner menu moves by exact 4 wheel deltas once (before {inner0:?}, after {inner1:?})"
    );
    assert_eq!(
        outer1, outer0,
        "double scroll bug: wheel over strata-variant-menu moved outer catalog-results offset ({outer0:?} -> {outer1:?})"
    );

    let outer_pt = point(
        inner_bounds.origin.x + px(30.0),
        inner_bounds.bottom() + px(60.0),
    );
    let (inner_pre, outer_pre) = view.read_with(vtc, |v, _| {
        (
            v.strata_variant_scroll.offset().y,
            v.catalog_results_scroll.offset().y,
        )
    });
    dispatch_wheels(vtc, outer_pt, -60.0, 3);
    let (inner_out, outer_out) = view.read_with(vtc, |v, _| {
        (
            v.strata_variant_scroll.offset().y,
            v.catalog_results_scroll.offset().y,
        )
    });
    assert!(outer_out < outer_pre, "wheel outside dropdown must scroll outer catalog (before {outer_pre:?}, after {outer_out:?})");
    assert_eq!(
        inner_out, inner_pre,
        "inner menu must not move when wheeling outside it"
    );
}

#[gpui::test]
fn file_select_menu_wheel_moves_only_inner_scroll(cx: &mut TestAppContext) {
    let (view, vtc) = mount_search(cx);
    view.update(vtc, |v, cx| {
        v.state.nav = NavSection::ModelSearch;
        v.state.catalog_tab = ModelTab::All;
        v.state.catalog_searched = true;
        v.state.catalog_searching = false;
        v.state.catalog_loading_files = false;
        v.state.catalog_results = (0u64..25)
            .map(|i| ModelSearchItem {
                repo_id: format!("org/model-{i}"),
                downloads: 100 + i,
                likes: 5,
                last_modified: None,
            })
            .collect();
        v.state.catalog_selected = Some("org/model-0".to_string());
        v.state.catalog_files = (0u64..25)
            .map(|i| CatalogFileInfo {
                name: format!("model-q{i}.gguf"),
                size_bytes: 1_000_000_000 + i * 1_000_000,
            })
            .collect();
        v.state.catalog_file_menu_open = true;
        cx.notify();
    });
    draw_now(vtc);
    draw_now(vtc);

    let (inner_max, outer_max) = view.read_with(vtc, |v, _| {
        (
            v.file_select_scroll.max_offset().y,
            v.catalog_results_scroll.max_offset().y,
        )
    });
    assert!(
        inner_max > px(0.0),
        "inner file-select menu must be scrollable (max_offset.y={inner_max:?})"
    );
    assert!(
        outer_max > px(0.0),
        "outer HF results page must be scrollable (max_offset.y={outer_max:?})"
    );

    let inner_bounds = view.read_with(vtc, |v, _| v.file_select_scroll.bounds());
    let inner_pt = point(
        inner_bounds.origin.x + px(30.0),
        inner_bounds.origin.y + px(40.0),
    );
    let (inner0, outer0) = view.read_with(vtc, |v, _| {
        (
            v.file_select_scroll.offset().y,
            v.catalog_results_scroll.offset().y,
        )
    });
    dispatch_wheels(vtc, inner_pt, -60.0, 4);
    let (inner1, outer1) = view.read_with(vtc, |v, _| {
        (
            v.file_select_scroll.offset().y,
            v.catalog_results_scroll.offset().y,
        )
    });
    assert_eq!(
        inner1,
        inner0 - px(240.0),
        "inner file list moves by exact 4 wheel deltas once (before {inner0:?}, after {inner1:?})"
    );
    assert_eq!(
        outer1, outer0,
        "double scroll bug: wheel over file-select-menu moved outer catalog-results offset ({outer0:?} -> {outer1:?})"
    );
}

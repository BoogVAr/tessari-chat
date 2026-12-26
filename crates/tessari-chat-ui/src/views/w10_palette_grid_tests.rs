//! W10 BUG-20261226-4 GPUI window tests: command palette fixed grid columns,
//! zero-pixel shift on active selection change, and long command containment.

use std::sync::Arc;

use gpui::{
    px, AnyWindowHandle, Bounds, Entity, Focusable, Pixels, TestAppContext, VisualTestContext,
};

use super::RootView;
use crate::views::test_store::{sample_chat, sample_skills, FakeStore};
use crate::SkillItem;

fn draw_now(vtc: &mut VisualTestContext) {
    vtc.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

fn window_handle(vtc: &mut VisualTestContext) -> AnyWindowHandle {
    vtc.update(|window, _cx| window.window_handle())
}

fn bounds_of(vtc: &mut VisualTestContext, prefix: &str, at: usize) -> Bounds<Pixels> {
    let leaked: &'static str = Box::leak(format!("{prefix}-{at}").into_boxed_str());
    vtc.debug_bounds(leaked)
        .unwrap_or_else(|| panic!("missing debug selector {prefix}-{at}"))
}

fn open_palette(
    cx: &mut TestAppContext,
    extra_skills: Vec<SkillItem>,
) -> (Entity<RootView>, &mut VisualTestContext) {
    let chat = sample_chat(1);
    let mut skills = sample_skills();
    skills.extend(extra_skills);
    let store = Arc::new(FakeStore::with_chat_and_skills(chat, skills));
    let (view, vtc) = cx.add_window_view(move |window, cx| RootView::new(store, window, cx));
    vtc.run_until_parked();
    vtc.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    let fh = view.read_with(vtc, |v, cx| v.composer.focus_handle(cx));
    vtc.update(|window, cx| fh.focus(window, cx));
    draw_now(vtc);
    let wh = window_handle(vtc);
    vtc.cx.simulate_keystrokes(wh, "/");
    draw_now(vtc);
    draw_now(vtc);
    assert!(
        view.read_with(vtc, |v, _| v.palette_open),
        "typing slash opens command palette"
    );
    let rows_len = view.read_with(vtc, |v, cx| v.palette_rows(cx).len());
    assert!(rows_len >= 3, "palette has rows for grid test: {rows_len}");
    (view, vtc)
}

#[test]
fn w10_palette_columns_aligned_on_common_grid() {
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = open_palette(&mut cx, Vec::new());
    let row_n = view.read_with(vtc, |v, cx| v.palette_rows(cx).len()).min(5);

    let mut cmd_xs = Vec::new();
    let mut desc_xs = Vec::new();
    let mut cmd_ws = Vec::new();
    let mut marker_ws = Vec::new();
    for i in 0..row_n {
        let m = bounds_of(vtc, "palette-marker", i);
        let c = bounds_of(vtc, "palette-cmd", i);
        let d = bounds_of(vtc, "palette-desc", i);
        marker_ws.push(f32::from(m.size.width));
        cmd_xs.push(f32::from(c.origin.x));
        cmd_ws.push(f32::from(c.size.width));
        desc_xs.push(f32::from(d.origin.x));
    }
    assert!(
        marker_ws.iter().all(|w| *w >= 11.5),
        "marker slot width stays fixed >= 11.5px on every row: {marker_ws:?}"
    );
    assert!(
        cmd_xs.iter().all(|x| (*x - cmd_xs[0]).abs() < 0.5),
        "all command labels start on one vertical grid x: {cmd_xs:?}"
    );
    assert!(
        cmd_ws.iter().all(|w| (*w - cmd_ws[0]).abs() < 0.5),
        "all command columns share one fixed width: {cmd_ws:?}"
    );
    assert!(
        desc_xs.iter().all(|x| (*x - desc_xs[0]).abs() < 0.5),
        "all descriptions start on one vertical grid x (got {desc_xs:?}, cmd widths {cmd_ws:?})"
    );
}

#[test]
fn w10_palette_active_change_zero_pixel_shift() {
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let mut extras = Vec::new();
    for (idx, nm) in [
        "w10-long-command-alpha-beta-gamma",
        "w10-medium-long-command-delta",
    ]
    .iter()
    .enumerate()
    {
        extras.push(SkillItem {
            id: format!("custom:w10-shift-{idx}"),
            name: (*nm).to_string(),
            description:
                "Selection state must never shift grid columns or row height even when this description is wide enough to stress flex layout."
                    .to_string(),
            source: "custom".to_string(),
            path: format!("/tmp/w10-shift-{idx}"),
            enabled: true,
            load_error: None,
        });
    }
    let (view, vtc) = open_palette(&mut cx, extras);
    // Measure all rendered palette rows (scroll container paints all children).
    let rows_info: Vec<(usize, String)> = view.read_with(vtc, |v, cx| {
        v.palette_rows(cx)
            .into_iter()
            .enumerate()
            .map(|(i, (cmd, _, _))| (i, cmd))
            .collect()
    });
    // Pick builtin row 0 plus the two long skill rows indices.
    let mut targets = vec![0_usize];
    for (idx, cmd) in &rows_info {
        if cmd.contains("w10-long") || cmd.contains("w10-medium") {
            targets.push(*idx);
        }
    }
    assert_eq!(targets.len(), 3, "three target rows found: {targets:?}");

    let snap_row = |vtc: &mut VisualTestContext, r: usize| {
        let m = bounds_of(vtc, "palette-marker", r);
        let c = bounds_of(vtc, "palette-cmd", r);
        let d = bounds_of(vtc, "palette-desc", r);
        let rr = bounds_of(vtc, "palette-row", r);
        (
            f32::from(m.origin.x),
            f32::from(m.size.width),
            f32::from(c.origin.x),
            f32::from(c.size.width),
            f32::from(d.origin.x),
            f32::from(rr.origin.y),
            f32::from(rr.size.height),
        )
    };
    let base: Vec<_> = targets.iter().map(|&r| snap_row(vtc, r)).collect();
    for &target in &targets {
        view.update(vtc, |v, cx| {
            v.palette_index = target;
            cx.notify();
        });
        draw_now(vtc);
        draw_now(vtc);
        for (pos, &r) in targets.iter().enumerate() {
            let (b_m, b_mw, b_c, b_cw, b_d, b_y, b_h) = base[pos];
            let (m, mw, c, cw, d, y, h) = snap_row(vtc, r);
            assert!(
                (m - b_m).abs() < 0.01
                    && (mw - b_mw).abs() < 0.01
                    && (c - b_c).abs() < 0.01
                    && (cw - b_cw).abs() < 0.01
                    && (d - b_d).abs() < 0.01
                    && (y - b_y).abs() < 0.01
                    && (h - b_h).abs() < 0.01,
                "row {r} moved/size-changed when active moved to {target}: base=({b_m:.2},{b_mw:.2},{b_c:.2},{b_cw:.2},{b_d:.2},{b_y:.2},{b_h:.2}) now=({m:.2},{mw:.2},{c:.2},{cw:.2},{d:.2},{y:.2},{h:.2})"
            );
        }
    }
}

#[test]
fn w10_palette_long_namespaced_command_clipped_inside_popup() {
    let long_skill = SkillItem {
        id: "custom:w10-long-skill".to_string(),
        name: "bgv-ai-agent-framework:bgv-using-framework".to_string(),
        description:
            "Detailed guidance for production agent workflows and tool orchestration with long explanations that must never overflow the command palette popup surface or push neighboring rows off grid. "
                .to_string()
                .repeat(2),
        source: "custom".to_string(),
        path: "/tmp/w10-long-skill".to_string(),
        enabled: true,
        load_error: None,
    };
    let mut cx = TestAppContext::single();
    cx.update(gpui_component::init);
    let (view, vtc) = open_palette(&mut cx, vec![long_skill]);
    let long_command = "/bgv-ai-agent-framework:bgv-using-framework".to_string();
    let long_idx = view.read_with(vtc, |v, cx| {
        v.palette_rows(cx)
            .iter()
            .position(|(cmd, _, _)| cmd == &long_command)
    });
    let li = long_idx.unwrap_or_else(|| panic!("long namespaced skill row present in palette"));
    let popup = vtc
        .debug_bounds("command-palette")
        .unwrap_or_else(|| panic!("command-palette popup bounds present"));
    let l_marker = bounds_of(vtc, "palette-marker", li);
    let l_cmd = bounds_of(vtc, "palette-cmd", li);
    let l_desc = bounds_of(vtc, "palette-desc", li);
    let l_row = bounds_of(vtc, "palette-row", li);
    let r0_cmd = bounds_of(vtc, "palette-cmd", 0);
    let r0_desc = bounds_of(vtc, "palette-desc", 0);
    assert!(
        (f32::from(l_cmd.size.width) - f32::from(r0_cmd.size.width)).abs() < 0.5,
        "command column width stays fixed on long namespaced row: long={} row0={}",
        f32::from(l_cmd.size.width),
        f32::from(r0_cmd.size.width)
    );
    assert!(
        (f32::from(l_desc.origin.x) - f32::from(r0_desc.origin.x)).abs() < 0.5,
        "description column x unchanged on long command: long_x={} row0_x={}",
        f32::from(l_desc.origin.x),
        f32::from(r0_desc.origin.x)
    );
    assert!(
        f32::from(l_marker.size.width) >= 11.5,
        "marker slot width not shrunk by long command/description: {}",
        f32::from(l_marker.size.width)
    );
    assert!(
        f32::from(l_desc.right()) <= f32::from(popup.right()) - 0.5
            && f32::from(l_row.right()) <= f32::from(popup.right()) + 1.0,
        "description and row stay inside palette popup right edge: desc_right={} row_right={} popup_right={}",
        f32::from(l_desc.right()),
        f32::from(l_row.right()),
        f32::from(popup.right())
    );
}

//! Strict RED unit tests for sidebar hover marquee pure state machine.

use std::time::{Duration, UNIX_EPOCH};

use tessari_chat_types::ChatId;

use crate::sidebar_marquee::{
    estimated_overflow_px, relative_age_label, MarqueePhase, MarqueeState,
};

#[test]
fn sidebar_marquee_dwell_then_scroll_then_clamp_then_hold_then_leave() {
    let mut s = MarqueeState::new();
    let id = ChatId::new();
    let g0 = s.generation();
    let g1 = s.enter(id, 120.0);
    assert!(g1 > g0, "generation must increase on enter");
    assert_eq!(s.hovered(), Some(id));
    assert_eq!(s.phase(), MarqueePhase::Dwell);
    assert_eq!(s.offset_px(), 0.0);
    assert!(!s.popover_visible(), "popover must wait for dwell");

    s.tick(150.0, 120.0);
    assert_eq!(s.offset_px(), 0.0);
    assert_eq!(s.phase(), MarqueePhase::Dwell);
    assert!(!s.popover_visible());

    s.tick(150.0, 120.0);
    assert_eq!(
        s.offset_px(),
        0.0,
        "exact dwell boundary has zero scroll travel yet"
    );
    assert!(
        s.popover_visible(),
        "popover becomes visible at hover dwell"
    );

    s.tick(100.0, 120.0);
    assert!(
        (s.offset_px() - 4.0).abs() < 0.001,
        "100ms at 0.04px/ms must move exactly 4px, got {}",
        s.offset_px()
    );
    assert_eq!(s.phase(), MarqueePhase::Scrolling);

    s.tick(10_000.0, 120.0);
    assert!(
        (s.offset_px() - 120.0).abs() < 0.001,
        "offset must clamp at 120px overflow, got {}",
        s.offset_px()
    );
    assert!(s.offset_px() <= 120.0);
    s.tick(5_000.0, 120.0);
    assert!(
        (s.offset_px() - 120.0).abs() < 0.001,
        "clamped end position never drifts"
    );
    assert_eq!(s.phase(), MarqueePhase::EndHold);

    let gl = s.leave(id);
    assert!(gl > g1, "generation increases on leave to invalidate timer");
    assert_eq!(s.hovered(), None);
    assert_eq!(s.offset_px(), 0.0, "instant reset on leave");
    assert_eq!(s.phase(), MarqueePhase::Idle);
    assert!(!s.popover_visible());
}

#[test]
fn sidebar_marquee_short_title_never_scrolls_and_stale_leave_ignored() {
    let mut s = MarqueeState::new();
    let a = ChatId::new();
    let b = ChatId::new();
    s.enter(a, 0.0);
    s.tick(300.0, 0.0);
    s.tick(2_000.0, 0.0);
    assert_eq!(s.offset_px(), 0.0);
    assert_eq!(
        s.phase(),
        MarqueePhase::Idle,
        "non-overflowing title never enters scrolling phase"
    );
    assert!(s.popover_visible());

    s.enter(a, 80.0);
    s.tick(400.0, 80.0);
    let off = s.offset_px();
    assert!(
        off > 0.0,
        "overflowing title moved during 400ms dwell-plus-scroll: {off}"
    );
    let before_stale = s.offset_px();
    s.leave(b);
    assert_eq!(
        s.hovered(),
        Some(a),
        "leave from different row must not clear current hover"
    );
    assert!((s.offset_px() - before_stale).abs() < 0.001);

    s.enter(b, 60.0);
    assert_eq!(
        s.offset_px(),
        0.0,
        "switching directly to another row resets offset to 0"
    );
    assert_eq!(s.phase(), MarqueePhase::Dwell);
    s.leave(b);
    assert_eq!(s.hovered(), None);
    assert_eq!(s.offset_px(), 0.0);
}

#[test]
fn sidebar_marquee_reduced_motion_and_focus_keep_offset_zero_with_popover() {
    let mut s = MarqueeState::new();
    let id = ChatId::new();
    s.set_reduced_motion(true);
    s.enter(id, 200.0);
    s.tick(5_000.0, 200.0);
    assert_eq!(
        s.offset_px(),
        0.0,
        "reduced motion keeps text offset static at 0"
    );
    assert!(
        s.popover_visible(),
        "reduced motion still shows popover carrying full context"
    );

    s.set_reduced_motion(false);
    s.set_focus_static(true);
    s.tick(5_000.0, 200.0);
    assert_eq!(
        s.offset_px(),
        0.0,
        "keyboard focus static mode keeps offset 0"
    );
    assert!(s.popover_visible());
}

#[test]
fn sidebar_marquee_overflow_estimate_and_age_formatter_exact_literals() {
    assert_eq!(
        estimated_overflow_px("short", 200.0),
        0.0,
        "5 chars fit in 200px slot"
    );
    let long = "abcdefghij".repeat(20);
    assert_eq!(
        estimated_overflow_px(&long, 120.0),
        1_480.0,
        "200 chars * 8px - 120px = 1480px literal overflow"
    );
    assert_eq!(
        estimated_overflow_px("", 0.0),
        0.0,
        "empty title never has negative overflow"
    );

    let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
    let cases = [
        (0_u64, "now"),
        (59, "now"),
        (60, "1m"),
        (90, "1m"),
        (3_599, "59m"),
        (3_600, "1h"),
        (7_200, "2h"),
        (86_400, "1d"),
        (259_200, "3d"),
    ];
    for (secs_ago, expected) in cases {
        let updated = now - Duration::from_secs(secs_ago);
        assert_eq!(
            relative_age_label(now, updated),
            expected,
            "age for {secs_ago}s ago must match literal"
        );
    }
    let future = now + Duration::from_secs(120);
    assert_eq!(
        relative_age_label(now, future),
        "now",
        "clock skew future timestamp clamps to now"
    );
}

#[test]
fn sidebar_marquee_source_guard_ascii_limits_and_banned_tokens() {
    let banned_delay = concat!("sle", "ep");
    let banned_unwrap = concat!(".un", "wrap(");
    let banned_expect = concat!(".ex", "pect(");
    let banned_allow = concat!("#[", "allow(");
    for text in [
        include_str!("sidebar_marquee.rs"),
        include_str!("views/sidebar_marquee.rs"),
    ] {
        assert!(text.is_ascii(), "new module must be pure ASCII");
        assert!(
            !text.to_ascii_lowercase().contains(banned_delay),
            "banned delay token in module"
        );
        assert!(
            !text.contains(banned_unwrap) && !text.contains(banned_expect),
            "no unwrap or expect in new module"
        );
        assert!(
            !text.contains(banned_allow),
            "no allow attribute in new module"
        );
        assert!(
            text.lines().count() <= 500,
            "new module must stay <=500 lines"
        );
    }
}

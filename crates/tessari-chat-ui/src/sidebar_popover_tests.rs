//! Unit tests for popover pure content builder.

use std::time::{Duration, UNIX_EPOCH};

use tessari_chat_core::chats::{Chat, ChatProject};
use tessari_chat_types::{ChatId, ProjectId};

use crate::sidebar_popover::{popover_content, POPOVER_GAP_PX, POPOVER_MAX_WIDTH_PX};

fn chat_fixture(
    title: &str,
    project_id: Option<ProjectId>,
    working_dir: Option<&str>,
    updated_secs: u64,
) -> Chat {
    let t = UNIX_EPOCH + Duration::from_secs(updated_secs);
    Chat::from_parts(
        ChatId::new(),
        title.to_string(),
        t,
        t,
        Vec::new(),
        project_id,
        working_dir.map(str::to_string),
    )
}

#[test]
fn sidebar_popover_title_single_line_no_newline_and_short_kept() {
    let c = chat_fixture("Fix login redirect bug", None, None, 100);
    let content = popover_content(&c, &[], UNIX_EPOCH + Duration::from_secs(1_000));
    assert_eq!(content.title, "Fix login redirect bug");

    let multiline = chat_fixture(
        "Design review notes\nwith second line details",
        None,
        None,
        100,
    );
    let c2 = popover_content(&multiline, &[], UNIX_EPOCH + Duration::from_secs(1_000));
    assert_eq!(
        c2.title, "Design review notes with second line details",
        "newlines normalized to single spaces on one line"
    );
    assert!(!c2.title.contains('\n') && !c2.title.contains('\r'));
}

#[test]
fn sidebar_popover_context_uses_real_project_name_and_working_dir() {
    let pid = ProjectId::new();
    let p = ChatProject::new(pid, "Research Team", UNIX_EPOCH);
    let c = chat_fixture(
        "Quarterly plan",
        Some(pid),
        Some("/work/research/quarterly"),
        500,
    );
    let now = UNIX_EPOCH + Duration::from_secs(600);
    let content = popover_content(&c, &[p], now);
    assert_eq!(
        content.context_lines,
        vec![
            "Research Team".to_string(),
            "/work/research/quarterly".to_string()
        ],
        "context lines must be exact real project name and chat working directory"
    );
}

#[test]
fn sidebar_popover_context_fallbacks_when_no_project_or_dir() {
    let now = UNIX_EPOCH + Duration::from_secs(10_000);
    let updated = 10_000 - 7_200;
    let c = chat_fixture("Loose chat", None, None, updated);
    let content = popover_content(&c, &[], now);
    assert_eq!(content.context_lines.len(), 2, "always two context lines");
    assert_eq!(content.context_lines[0], "Ungrouped chat");
    assert_eq!(
        content.context_lines[1], "Last updated: 2h",
        "fallback uses real updated_at age label"
    );
    for line in &content.context_lines {
        assert!(
            !line.is_empty() && !line.contains('\n'),
            "every context line non-empty single line"
        );
    }
}

fn assert_layout_consts_in_bounds(max_w: f32, gap: f32) {
    assert!(
        (max_w - 420.0).abs() < 0.01,
        "max width must be 420px bound, got {max_w}"
    );
    assert!(
        (4.0..=16.0).contains(&gap),
        "gap must be within 4..16px, got {gap}"
    );
}

#[test]
fn sidebar_popover_unknown_project_and_blank_dir_fallbacks_and_bounds() {
    let pid_known = ProjectId::new();
    let pid_missing = ProjectId::new();
    let p = ChatProject::new(pid_known, "Known", UNIX_EPOCH);
    let now = UNIX_EPOCH + Duration::from_secs(1_000);
    let c = chat_fixture("Orphan", Some(pid_missing), Some("   "), 900);
    let content = popover_content(&c, &[p], now);
    assert_eq!(content.context_lines[0], "Ungrouped chat");
    assert_eq!(
        content.context_lines[1], "Last updated: 1m",
        "whitespace-only working_dir treated as missing"
    );
    assert_layout_consts_in_bounds(POPOVER_MAX_WIDTH_PX, POPOVER_GAP_PX);
}

#[test]
fn sidebar_popover_source_guard_ascii_limits_and_no_banned_tokens() {
    let banned_delay = concat!("sle", "ep");
    let banned_unwrap = concat!(".un", "wrap(");
    let banned_expect = concat!(".ex", "pect(");
    let banned_allow = concat!("#[", "allow(");
    let banned_block = concat!("block", "_on");
    for text in [
        include_str!("sidebar_popover.rs"),
        include_str!("views/sidebar_popover.rs"),
    ] {
        assert!(text.is_ascii(), "popover module must be ASCII");
        let low = text.to_ascii_lowercase();
        assert!(
            !low.contains(banned_delay),
            "banned delay token in popover module"
        );
        assert!(
            !text.contains(banned_unwrap)
                && !text.contains(banned_expect)
                && !text.contains(banned_allow)
        );
        assert!(
            !text.contains(banned_block),
            "no block_on in popover module"
        );
        assert!(text.lines().count() <= 500);
    }
}

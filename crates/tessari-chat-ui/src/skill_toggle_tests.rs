//! Unit tests for `skill_toggle` pure helpers.

use crate::app::SkillItem;
use crate::skill_toggle::{disabled_skill_match, disabled_skill_notice, enabled_only};

fn item(id: &str, name: &str, enabled: bool) -> SkillItem {
    SkillItem {
        id: id.to_string(),
        name: name.to_string(),
        description: format!("desc {name}"),
        source: "installed".to_string(),
        path: format!("/skills/{name}"),
        enabled,
        load_error: None,
    }
}

#[test]
fn skill_toggle_notice_text_is_exact_and_trims_name() {
    assert_eq!(
        disabled_skill_notice("off-alpha"),
        "Skill 'off-alpha' is disabled in Settings"
    );
    assert_eq!(
        disabled_skill_notice("  spaced  "),
        "Skill 'spaced' is disabled in Settings"
    );
}

#[test]
fn skill_toggle_disabled_match_case_insensitive_and_enabled_unaffected() {
    let skills = vec![
        item("system:/a", "Mixed-Name", false),
        item("installed:/b", "on-skill", true),
    ];
    assert_eq!(
        disabled_skill_match(&skills, "mixed-name"),
        Some("Mixed-Name".to_string())
    );
    assert_eq!(disabled_skill_match(&skills, "on-skill"), None);
    assert_eq!(disabled_skill_match(&skills, "unknown-skill"), None);
    assert_eq!(disabled_skill_match(&[], "mixed-name"), None);
}

#[test]
fn skill_toggle_enabled_only_filters_disabled_preserving_order() {
    let skills = vec![
        item("a", "one", true),
        item("b", "two", false),
        item("c", "three", true),
    ];
    let out = enabled_only(&skills);
    let names: Vec<&str> = out.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["one", "three"]);
}

#[test]
fn skill_toggle_source_guard_ascii_and_clean() {
    let src = include_str!("skill_toggle.rs");
    assert!(src.is_ascii());
    assert!(!src.contains(".unwrap("));
    assert!(!src.contains(".expect("));
    assert!(!src.contains("#[allow("));
    assert!(!src.contains("block_on"));
    assert!(!src.to_lowercase().contains("sleep"));
}

#[test]
fn skill_toggle_status_labels_are_non_color_ascii() {
    assert_eq!(
        crate::skill_toggle::skill_toggle_status_label(true),
        "[*] Enabled"
    );
    assert_eq!(
        crate::skill_toggle::skill_toggle_status_label(false),
        "[-] Disabled"
    );
    assert!(crate::skill_toggle::skill_toggle_status_label(true).is_ascii());
    assert_eq!(
        crate::skill_toggle::skill_toggle_aria_label(true, "alpha"),
        "Disable skill: alpha"
    );
    assert_eq!(
        crate::skill_toggle::skill_toggle_aria_label(false, "alpha"),
        "Enable skill: alpha"
    );
}

#[test]
fn skill_selector_id_is_deterministic_and_safe() {
    let s = crate::skill_toggle::skill_selector_id("installed:/skills/alpha");
    assert!(!s.is_empty() && s.is_ascii());
    assert!(!s.contains(':') && !s.contains('/'));
    assert_eq!(
        s,
        crate::skill_toggle::skill_selector_id("installed:/skills/alpha")
    );
    assert_ne!(
        s,
        crate::skill_toggle::skill_selector_id("system:/skills/alpha")
    );
}

#[test]
fn skill_toggle_app_reducer_updates_skills_and_notice() {
    let mut st = crate::app::AppState::default();
    st.update(crate::app::Message::SkillsLoaded(vec![item(
        "a", "alpha", true,
    )]));
    assert_eq!(st.skills.len(), 1);
    assert!(st.skills_loaded);
    st.update(crate::app::Message::SkillsLoaded(vec![item(
        "a", "alpha", false,
    )]));
    assert!(
        !st.skills[0].enabled,
        "reducer applies store returned toggle state"
    );
    st.update(crate::app::Message::SkillStatusNotice(Some(
        "notice".to_string(),
    )));
    assert_eq!(st.skill_status_notice.as_deref(), Some("notice"));
    assert!(st.chats.is_empty(), "no chat rows appended");
}

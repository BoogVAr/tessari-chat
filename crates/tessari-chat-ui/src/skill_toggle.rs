//! Pure helpers for per-skill enable/disable chat behavior.

use crate::app::SkillItem;

/// Finds the first skill matching `name` (case-insensitive) and returns its
/// canonical name if that skill is disabled (`None` when enabled or unknown).
pub fn disabled_skill_match(skills: &[SkillItem], name: &str) -> Option<String> {
    let trimmed = name.trim();
    skills
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(trimmed))
        .and_then(|s| {
            if s.enabled {
                None
            } else {
                Some(s.name.clone())
            }
        })
}

/// Exact local non-secret notice shown when a user invokes a disabled skill.
pub fn disabled_skill_notice(name: &str) -> String {
    format!("Skill '{}' is disabled in Settings", name.trim())
}

/// Filters a skill list to enabled skills, preserving order.
pub fn enabled_only(skills: &[SkillItem]) -> Vec<SkillItem> {
    skills.iter().filter(|s| s.enabled).cloned().collect()
}

/// Non-color persistent toggle label (`R-003` ASCII marker + text).
pub fn skill_toggle_status_label(enabled: bool) -> &'static str {
    if enabled {
        "[*] Enabled"
    } else {
        "[-] Disabled"
    }
}

/// Accessible aria label for the toggle button.
pub fn skill_toggle_aria_label(enabled: bool, name: &str) -> String {
    if enabled {
        format!("Disable skill: {name}")
    } else {
        format!("Enable skill: {name}")
    }
}

/// Deterministic selector suffix derived from registry id (`source:path`).
pub fn skill_selector_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

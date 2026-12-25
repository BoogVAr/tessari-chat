//! DB row representations (exact copies of what is stored).

use serde::{Deserialize, Serialize};

/// Stored skill registry row. The id is `source:path` so re-scans upsert
/// stably and vanished skills can be dropped by key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SkillEntity {
    /// Registry key: `source:path`.
    pub id: String,
    /// Display name (from SKILL.md).
    pub name: String,
    /// One-line description (from SKILL.md).
    pub description: String,
    /// Which group owns the entry: `system`, `installed`, `custom`.
    pub source: String,
    /// Whether skill is enabled for offers and chat (absent in old rows -> true).
    #[serde(default = "default_skill_enabled")]
    pub enabled: bool,
    /// Directory holding the skill's SKILL.md.
    pub path: String,
    /// Registration time (unix millis).
    pub added_at_millis: i64,
    /// Last refresh time (unix millis).
    pub updated_at_millis: i64,
}

fn default_skill_enabled() -> bool {
    true
}

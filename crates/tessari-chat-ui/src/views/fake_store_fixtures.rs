//! Shared FakeStore fixture builders extracted to keep `test_store.rs` under 500 lines.

use std::sync::{Arc, Mutex};

use tessari_chat_core::chats::Chat;

use super::test_store::FakeStore;
use crate::{AppSettings, SkillItem};

impl FakeStore {
    pub(crate) fn with_chat_and_skills(chat: Chat, skills: Vec<SkillItem>) -> Self {
        Self {
            chats: vec![chat],
            skills,
            compact_calls: Arc::new(Mutex::new(Vec::new())),
            injected_skills: Arc::new(Mutex::new(Vec::new())),
            skill_md_calls: Arc::new(Mutex::new(Vec::new())),
            skill_toggles: Arc::new(Mutex::new(Vec::new())),
            resolved_questions: Arc::new(Mutex::new(Vec::new())),
            mcp_rows: Mutex::new(Vec::new()),
            mcp_deleted_ids: Mutex::new(Vec::new()),
            mcp_test_calls: Mutex::new(Vec::new()),
            append_user_calls: Arc::new(Mutex::new(Vec::new())),
            stream_reply_count: Arc::new(Mutex::new(0)),
            mcp_saved_forms: Mutex::new(Vec::new()),
            mcp_cached_tool_map: Mutex::new(std::collections::BTreeMap::new()),
            mcp_tool_disabled_map: Mutex::new(std::collections::BTreeMap::new()),
            app_settings: Mutex::new(AppSettings::default()),
            cloud: Default::default(),
        }
    }
}

fn skill(name: &str, description: &str) -> SkillItem {
    SkillItem {
        id: format!("system:{name}"),
        name: name.to_string(),
        description: description.to_string(),
        source: "system".to_string(),
        path: format!("/tmp/fake-skills/{name}"),
        enabled: true,
        load_error: None,
    }
}

pub(crate) fn sample_skills() -> Vec<SkillItem> {
    vec![
        skill("rust-dev", "Rust development skill"),
        skill("review", "Review code changes carefully"),
        skill("deploy", "Deploy release artifacts"),
    ]
}

impl FakeStore {
    pub(crate) fn toggle_skill_for_test(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<Vec<SkillItem>, String> {
        if let Ok(mut log) = self.skill_toggles.lock() {
            log.push((id.to_string(), enabled));
        }
        let mut next = self.skills.clone();
        let mut found = false;
        for s in next.iter_mut() {
            if s.id == id {
                s.enabled = enabled;
                found = true;
            }
        }
        if !found {
            return Err(format!("unknown skill id {id}"));
        }
        Ok(next)
    }
}

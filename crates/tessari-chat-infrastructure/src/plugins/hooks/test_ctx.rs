//! Shared small fixture context builder for generic engine unit tests.

use std::path::PathBuf;

use super::engine::{HookEvalContext, LoadedContextTracker};
use super::model::HookEvent;

pub(crate) struct CtxFixture {
    pub root: PathBuf,
    pub cwd: PathBuf,
    pub plugin_root: PathBuf,
    pub loaded: LoadedContextTracker,
}

impl CtxFixture {
    pub(crate) fn new(tag: &str) -> Self {
        let base =
            std::env::temp_dir().join(format!("pg6-generic-ctx-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let cwd = base.join("cwd");
        let plugin_root = base.join("plugin");
        for d in [&cwd, &plugin_root] {
            std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("mkdir: {e}"));
        }
        Self {
            root: base,
            cwd,
            plugin_root,
            loaded: LoadedContextTracker::default(),
        }
    }

    pub(crate) fn context<'a>(&'a self, event: HookEvent, prompt: &'a str) -> HookEvalContext<'a> {
        HookEvalContext {
            event,
            session_source: "startup",
            trigger: "manual",
            prompt,
            tool_name: "bash",
            tool_input_json: "{}",
            tool_output: "",
            context_text: "",
            last_assistant_message: "",
            cwd: &self.cwd,
            plugin_root: &self.plugin_root,
            mode: "auto",
            context_tokens: None,
            context_window_tokens: 1_000_000,
            loaded: &self.loaded,
        }
    }
}

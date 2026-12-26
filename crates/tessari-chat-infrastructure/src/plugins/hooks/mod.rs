//! Generic declarative plugin hook engine (pure Rust primitives; rules live in plugin JSON).

mod command_hooks;
mod engine;
mod file_check;
mod model;
mod model_condition;
mod predicate;

#[cfg(test)]
mod command_group_tests;
#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod engine_sandbox_tests;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod test_ctx;

pub use command_hooks::{
    load_plugin_command_hooks, matcher_matches_entry, parse_command_hooks_value, run_command_hook,
    CommandHookEntry, CommandHookResult,
};
pub use engine::{
    evaluate_declarative, merge_hook_outcomes, HookAuditItem, HookEmission, HookEvalContext,
    HookOutcome, HookSessionState, LoadedContextTracker,
};
pub use model::{
    parse_rules_json, parse_rules_values, CompiledRule, Condition, HookAction, HookEvent,
    HookFailurePolicy, MatchOp, TextField, MAX_ACTIONS_PER_RULE, MAX_COND_DEPTH, MAX_COND_NODES,
    MAX_CONTEXT_INJECT_CHARS, MAX_INPUT_CHARS, MAX_PATTERN_LEN, MAX_RULES_PER_PLUGIN,
    MAX_SESSION_FLAGS,
};

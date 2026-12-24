//! Exact dsh `get_goal`/`create_goal`/`update_goal` tool schemas and `tool:goal` prompt section.

use serde_json::{json, Value};
use tessari_chat_core::engines::ToolSpec;

const UPDATE_ACTIONS: [&str; 5] = ["edit", "pause", "resume", "complete", "blocked"];

const CREATE_DESCRIPTION: &str = "Create a persisted goal that keeps this session working across automatic continuation rounds. Use it when the direct human request is a long-running objective, even if the user did not say \"goal\"; not for single-turn work.";
const GET_DESCRIPTION: &str =
    "Read the current session goal, including the id and revision that update_goal requires.";

/// Exact `tool:goal` `systemPrompt.section` text (`guidance(3)` in `dsh-tool-goal`).
pub const GOAL_TOOL_PROMPT_SECTION: &str = "create_goal may infer goal intent from a direct human request in any language. After session resume or fork, an active goal is disarmed: when a human asks to continue or resume in any wording or language, use update_goal action resume to rearm it. Mark complete only when the objective is actually achieved. Mark blocked only after the same blocking condition persists for at least 3 consecutive goal rounds, and report that concrete condition in blocked_reason; difficulty, uncertainty, or useful remaining work is not blocked.";

fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

fn prop_json(ty: &str, description: &str) -> String {
    serde_json::to_string(&json!({"type": ty, "description": description}))
        .unwrap_or_else(|_| "{}".to_string())
}

pub fn goal_tool_specs() -> Vec<ToolSpec> {
    let update_props = [
        ("goal_id", prop_json("string", "Exact id returned by get_goal.")),
        (
            "revision",
            prop_json("number", "Exact positive revision returned by get_goal."),
        ),
        (
            "action",
            format!(
                "{{\"type\":\"string\",\"enum\":{},\"description\":{}}}",
                json!(UPDATE_ACTIONS),
                json_str("edit, pause, and resume require a direct top-level human request. complete and blocked are also allowed during an automatic continuation of this goal; blocked is rejected before the configured minimum round count."),
            ),
        ),
        (
            "objective",
            prop_json("string", "Replacement objective; valid only with action edit."),
        ),
        (
            "max_goal_rounds",
            prop_json("number", "Replacement cap; valid only with action edit."),
        ),
        (
            "blocked_reason",
            prop_json("string", "Required only with action blocked: the concrete condition that persisted across rounds and blocks progress."),
        ),
    ];
    let create_props = [
        (
            "objective",
            prop_json(
                "string",
                "The concrete completion objective inferred from the direct human request.",
            ),
        ),
        (
            "max_goal_rounds",
            prop_json(
                "number",
                "Optional positive safe-integer limit on automatic continuation rounds.",
            ),
        ),
    ];
    vec![
        ToolSpec {
            name: "get_goal".to_string(),
            description: GET_DESCRIPTION.to_string(),
            parameters_json: super::contracts::schema(&[], &[]),
        },
        ToolSpec {
            name: "create_goal".to_string(),
            description: CREATE_DESCRIPTION.to_string(),
            parameters_json: super::contracts::schema(&create_props, &["objective"]),
        },
        ToolSpec {
            name: "update_goal".to_string(),
            description: "Update the current goal.".to_string(),
            parameters_json: super::contracts::schema(
                &update_props,
                &["goal_id", "revision", "action"],
            ),
        },
    ]
}

pub(crate) fn spec_and_keys(name: &str) -> Option<(Value, &'static [&'static str])> {
    let specs = goal_tool_specs();
    let spec = specs.into_iter().find(|s| s.name == name)?;
    let keys: &[&str] = match name {
        "create_goal" => &["objective", "max_goal_rounds"],
        "update_goal" => &[
            "goal_id",
            "revision",
            "action",
            "objective",
            "max_goal_rounds",
            "blocked_reason",
        ],
        _ => &[],
    };
    let schema = serde_json::from_str::<Value>(&spec.parameters_json).ok()?;
    Some((schema, keys))
}

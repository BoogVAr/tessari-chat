//! Exact node-dumped schemas and descriptions for B6 delegation and workflow tools.

use tessari_chat_core::engines::ToolSpec;

pub(crate) const SUBAGENT_PARAMS: &str = "{\"type\":\"object\",\"properties\":{\"cwd\":{\"type\":\"string\",\"description\":\"Initial child working directory. Relative paths use your current directory; omitted inherits it. Later directory changes in either agent are independent.\"},\"description\":{\"type\":\"string\",\"description\":\"A short (3-5 word) description of the delegated task, for display.\"},\"prompt\":{\"type\":\"string\",\"description\":\"The complete, self-contained task for the subagent. It does not share this conversation's context, so include everything it needs.\"},\"provider\":{\"type\":\"string\",\"description\":\"LLM provider route for the child. Supply together with model; omit both to use configured child defaults or inherit the parent route.\"},\"model\":{\"type\":\"string\",\"description\":\"Model id interpreted by provider. Supply together with provider; omit both to use configured child defaults or inherit the parent route.\"},\"reasoning_effort\":{\"type\":\"string\",\"description\":\"Adapter-owned reasoning effort for the effective child route. Omit to inherit a compatible configured/parent effort or use a newly selected model's default.\"}},\"required\":[\"description\",\"prompt\"]}";
pub(crate) const SUBAGENT_DESC: &str = "Delegate a self-contained task to a subagent (a separate agent that works in its own context) to offload focused, independent work \u{2014} research, a scoped implementation, an analysis \u{2014} so it does not consume this conversation's context. The subagent returns its result, not its intermediate steps. This tool starts an independently managed subagent and immediately returns its id. The runtime notifies you when it finishes. The child reports results with `send_message`; use `send_message` to steer it while running or continue its conversation after it finishes. Child LLM selection is optional. Omit `provider`, `model`, and `reasoning_effort` to use configured child defaults and inherit compatible missing values from the parent Agent. Supply `provider` and `model` together after using `list_subagent_models` to inspect advertised routes and efforts. Changing the effective route without naming an effort uses the selected model's default effort.";
pub(crate) const SUBAGENT_FORK_PARAMS: &str = "{\"type\":\"object\",\"properties\":{\"cwd\":{\"type\":\"string\",\"description\":\"Initial child working directory. Relative paths use your current directory; omitted inherits it. Later directory changes in either agent are independent.\"},\"description\":{\"type\":\"string\",\"description\":\"A short (3-5 word) description of the delegated task, for display.\"},\"prompt\":{\"type\":\"string\",\"description\":\"The task for the subagent. It already sees this conversation's completed turns, so build on them freely and state only what is new.\"}},\"required\":[\"description\",\"prompt\"]}";
pub(crate) const SUBAGENT_FORK_DESC: &str = "Delegate a task to a subagent that inherits this conversation: a child agent seeded with all completed turns so far (it does not see the current in-flight turn). Use this when the subtask builds on this conversation's context \u{2014} a follow-up analysis, a review, a continuation \u{2014} without consuming this conversation's context for the work itself. You receive its result, not its intermediate steps. This tool starts an independently managed subagent and immediately returns its id. The runtime notifies you when it finishes. The child reports results with `send_message`; use `send_message` to steer it while running or continue its conversation after it finishes.";
pub(crate) const LIST_AGENTS_PARAMS: &str = "{\"type\":\"object\",\"properties\":{\"scope\":{\"type\":\"string\",\"description\":\"children (default) lists direct children, which accept send_message in any status. descendants lists the whole tree below you with each entry's parent session id and depth; entries deeper than 1 accept only interrupt_agent.\",\"enum\":[\"children\",\"descendants\"]}}}";
pub(crate) const LIST_AGENTS_DESC: &str = "List subagents you started, with their ids, labels, and status. running means it is working; inactive means it is not currently working. You will be notified when a subagent finishes; there is no need to keep checking its status. Use send_message to continue the conversation.";
pub(crate) const SEND_MESSAGE_PARAMS: &str = "{\"type\":\"object\",\"properties\":{\"agent_id\":{\"type\":\"string\",\"description\":\"The agent id of your direct continuable child, or your direct parent when you are a resident continuable child.\"},\"message\":{\"type\":\"string\",\"description\":\"The message to deliver to the agent.\"}},\"required\":[\"agent_id\",\"message\"]}";
pub(crate) const SEND_MESSAGE_DESC: &str = "Send a message to an agent. A working agent receives it at its next step; an idle agent starts a new turn with it. Returns delivery confirmation, not the agent's answer.";
pub(crate) const INTERRUPT_AGENT_PARAMS: &str = "{\"type\":\"object\",\"properties\":{\"agent_id\":{\"type\":\"string\",\"description\":\"The id of an agent created under you: your direct child or a deeper descendant.\"}},\"required\":[\"agent_id\"]}";
pub(crate) const INTERRUPT_AGENT_DESC: &str = "Ask a subagent to stop its current work. This call returns without waiting for it to stop. You can continue a local direct child's conversation later with send_message. External executions stop permanently and cannot receive follow-ups. Subagents it started will keep running.";
pub(crate) const LIST_SUBAGENT_MODELS_PARAMS: &str = "{\"type\":\"object\",\"properties\":{\"provider\":{\"type\":\"string\",\"description\":\"Registered LLM provider id. Omit to list providers.\"},\"model\":{\"type\":\"string\",\"description\":\"Exact model id to inspect. Requires provider; omit to list that provider's advertised models.\"}}}";
pub(crate) const LIST_SUBAGENT_MODELS_DESC: &str = "Discover LLM routes for subagents without changing the current Agent. Call with no arguments to list registered providers, with `provider` to list its advertised models, or with `provider` and `model` to inspect that exact model and its reasoning efforts. Catalog membership is advisory: an adapter may accept an unlisted model id. Use the returned ids with a delegation tool's `provider`, `model`, and `reasoning_effort` fields.";
pub(crate) const WORKFLOW_PARAMS: &str = "{\"type\":\"object\",\"properties\":{\"script\":{\"type\":\"string\",\"description\":\"The plain JavaScript body, not TypeScript and without an `export const meta` statement; top-level await is allowed. End with `return <value>`; the JSON-serializable value is this tool's result.\"},\"meta\":{\"type\":\"object\",\"description\":\"The workflow identity as plain JSON, not code.\",\"additionalProperties\":true,\"properties\":{\"name\":{\"type\":\"string\",\"description\":\"Short kebab-case workflow name.\"},\"description\":{\"type\":\"string\",\"description\":\"One-line description of what the workflow does.\"},\"whenToUse\":{\"type\":\"string\",\"description\":\"Optional guidance on when this workflow applies.\"},\"phases\":{\"type\":\"array\",\"description\":\"Optional phase declarations matched by phase() calls.\",\"items\":{\"type\":\"object\",\"additionalProperties\":true,\"properties\":{\"title\":{\"type\":\"string\",\"description\":\"The phase title phase() calls match by exact string.\"},\"detail\":{\"type\":\"string\",\"description\":\"Optional one-line description of the phase.\"},\"provider\":{\"type\":\"string\",\"description\":\"Optional provider override this phase is expected to use.\"},\"model\":{\"type\":\"string\",\"description\":\"Optional model override this phase is expected to use.\"}},\"required\":[\"title\"]}}},\"required\":[\"name\",\"description\"]},\"args\":{\"type\":\"object\",\"description\":\"Optional JSON input exposed to the script as the `args` global (wrap a bare list as a field, e.g. {\\\"files\\\": [...]}).\",\"additionalProperties\":true},\"run_in_background\":{\"type\":\"boolean\",\"description\":\"Run as a background job: return a job id immediately instead of waiting; the return value arrives with the completion notice.\"}},\"required\":[\"script\",\"meta\"]}";
pub(crate) const WORKFLOW_DESC: &str = "Run a JavaScript workflow script that orchestrates subagents at scale. Use this for work that fans out across many independent pieces \u{2014} an audit over many files, a migration, multi-angle research, adversarial verification of findings \u{2014} where you write the orchestration as a script instead of delegating turn by turn.\n\nScript-body hooks:\n- `agent(prompt, opts?): Promise<any>` \u{2014} run one subagent to completion. Without `opts.schema` it resolves to the child's final text; with `opts.schema` (an object-rooted JSON Schema using ONLY type/properties/required/additionalProperties/items/enum/const/oneOf) it resolves to the validated object. Resolves `null` when the child fails (filter with `.filter(Boolean)`). Other opts: `label` (display), `phase` (progress group), and independent `provider`/`model` LLM target overrides.\n- `pipeline(items, ...stages): Promise<any[]>` \u{2014} run each item through the stages independently with NO barrier between stages (prefer this for multi-stage work). Each stage receives `(prev, item, index)`. A stage throw drops that ITEM to `null` and skips its remaining stages.\n- `parallel(thunks): Promise<any[]>` \u{2014} run zero-argument functions concurrently and await ALL of them (a barrier; use only when a stage genuinely needs every prior result together). A throwing thunk resolves to `null`.\n- `phase(title)` \u{2014} start a progress phase; `log(message)` \u{2014} narrate progress; `args` \u{2014} the tool call's `args` input, verbatim.\n\nMisused hooks (bad arguments, unknown options, unsupported schemas, tripped caps) end the whole script instead of producing `null`. The script has no filesystem, network, timer, or Node.js APIs; the agents do the work.";

pub fn delegation_tool_specs() -> Vec<ToolSpec> {
    [
        ("subagent", SUBAGENT_DESC, SUBAGENT_PARAMS),
        ("subagent_fork", SUBAGENT_FORK_DESC, SUBAGENT_FORK_PARAMS),
        ("list_agents", LIST_AGENTS_DESC, LIST_AGENTS_PARAMS),
        ("send_message", SEND_MESSAGE_DESC, SEND_MESSAGE_PARAMS),
        (
            "interrupt_agent",
            INTERRUPT_AGENT_DESC,
            INTERRUPT_AGENT_PARAMS,
        ),
        (
            "list_subagent_models",
            LIST_SUBAGENT_MODELS_DESC,
            LIST_SUBAGENT_MODELS_PARAMS,
        ),
        ("workflow", WORKFLOW_DESC, WORKFLOW_PARAMS),
    ]
    .into_iter()
    .map(|(name, description, parameters_json)| ToolSpec {
        name: name.to_string(),
        description: description.to_string(),
        parameters_json: parameters_json.to_string(),
    })
    .collect()
}

pub(crate) fn delegation_schema_and_order(
    name: &str,
) -> Option<(&'static str, &'static [&'static str])> {
    match name {
        "subagent" => Some((
            SUBAGENT_PARAMS,
            &[
                "cwd",
                "description",
                "prompt",
                "provider",
                "model",
                "reasoning_effort",
            ],
        )),
        "subagent_fork" => Some((SUBAGENT_FORK_PARAMS, &["cwd", "description", "prompt"])),
        "list_agents" => Some((LIST_AGENTS_PARAMS, &["scope"])),
        "send_message" => Some((SEND_MESSAGE_PARAMS, &["agent_id", "message"])),
        "interrupt_agent" => Some((INTERRUPT_AGENT_PARAMS, &["agent_id"])),
        "list_subagent_models" => Some((LIST_SUBAGENT_MODELS_PARAMS, &["provider", "model"])),
        "workflow" => Some((
            WORKFLOW_PARAMS,
            &["script", "meta", "args", "run_in_background"],
        )),
        _ => None,
    }
}

//! Store loop entry points for B6 delegation/workflow tools and turn-end notices.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tessari_chat_infrastructure::tools::{
    list_subagent_models_text, validate_delegation_args, SubModelInfo, SubProviderInfo,
};
use tessari_chat_types::EngineId;

use super::child_agent::ChildContext;
use super::subagents::SubagentSupervisor;
use super::workflow_runner::execute_workflow_tool;

pub(crate) fn default_route_catalog(
    model_label: &str,
    engine_id: &EngineId,
    active_label: &str,
) -> (Vec<SubProviderInfo>, Vec<(String, String)>) {
    let pid = engine_id.as_str().to_string();
    let pname = if active_label.trim().is_empty() {
        pid.clone()
    } else {
        active_label.to_string()
    };
    let providers = vec![SubProviderInfo {
        id: pid.clone(),
        name: pname,
        models: vec![SubModelInfo {
            id: model_label.to_string(),
            name: model_label.to_string(),
            description: None,
            efforts: Vec::new(),
            default_effort: None,
        }],
    }];
    let routes = vec![(pid, model_label.to_string())];
    (providers, routes)
}

pub(crate) async fn execute_delegation_loop_tool(
    name: &str,
    args: &Value,
    ctx: &ChildContext,
    sup: &Arc<SubagentSupervisor>,
) -> Result<String, String> {
    validate_delegation_args(name, args)?;
    match name {
        "subagent" | "subagent_fork" => sup.spawn(name, args, ctx),
        "list_agents" => sup.list_agents(args, &ctx.owner),
        "send_message" => sup.send_message(
            args.get("agent_id").and_then(Value::as_str).unwrap_or(""),
            args.get("message").and_then(Value::as_str).unwrap_or(""),
            &ctx.owner,
        ),
        "interrupt_agent" => sup.interrupt(
            args.get("agent_id").and_then(Value::as_str).unwrap_or(""),
            &ctx.owner,
        ),
        "list_subagent_models" => {
            list_subagent_models_text(args, &ctx.providers, &ctx.allowed_routes)
        }
        "workflow" => execute_workflow_tool(args, ctx).await,
        other => Err(format!("unknown delegation tool: {other}")),
    }
}

pub(crate) async fn collect_subagent_turn_end(
    sup: &Arc<SubagentSupervisor>,
    owner: &str,
    cancel: &std::sync::atomic::AtomicBool,
    max_wait: Duration,
) -> Vec<String> {
    use std::sync::atomic::Ordering;
    let ready = sup.take_settled_notices(owner);
    if !ready.is_empty() || !sup.has_running_children(owner) {
        return ready;
    }
    let deadline = Instant::now() + max_wait;
    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        let notify_arc = sup.notify();
        {
            let fut = notify_arc.notified();
            tokio::pin!(fut);
            tokio::select! {
                _ = &mut fut => {}
                _ = tokio::time::timeout(Duration::from_millis(400), std::future::pending::<()>()) => {}
            }
        }
        let ready = sup.take_settled_notices(owner);
        if !ready.is_empty() {
            return ready;
        }
        if !sup.has_running_children(owner) {
            break;
        }
    }
    sup.take_settled_notices(owner)
}

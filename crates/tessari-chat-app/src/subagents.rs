//! Continuable owner-isolated subagent supervisor on the loaded chat engine.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::Value;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_types::{ChatId, MessageId};
use tokio::sync::Notify;

use tessari_chat_infrastructure::tools::{
    check_subagent_model_fields, render_list_agents, render_subagent_settlement,
    validate_delegation_args, AgentListRow,
};

use crate::child_agent::{
    child_offered_tools, cleanup_child_processes, completed_turn_prefix, run_child_agent_turn,
    ChildContext, ChildTurnRequest,
};

const MAX_ACTIVE_CHILDREN: usize = 4;
const MAX_TURNS_PER_WORKER: u32 = 16;

struct SubData {
    running: bool,
    inbox: Vec<String>,
    messages: Vec<ChatMessage>,
    stop_kind: String,
    last_text: String,
    notice_sent: bool,
    turns: u32,
}

struct SubagentHandle {
    id: String,
    owner: String,
    label: String,
    chat_id: ChatId,
    system_text: String,
    ctx: ChildContext,
    turn_cancel: Arc<std::sync::atomic::AtomicBool>,
    turn_notify: Arc<Notify>,
    data: Mutex<SubData>,
}

pub(crate) struct SubagentSupervisor {
    entries: Mutex<Vec<Arc<SubagentHandle>>>,
    next_id: AtomicU64,
    notify: Arc<Notify>,
}

pub(crate) fn shared_subagents() -> Arc<SubagentSupervisor> {
    static SUP: std::sync::OnceLock<Arc<SubagentSupervisor>> = std::sync::OnceLock::new();
    Arc::clone(SUP.get_or_init(|| Arc::new(SubagentSupervisor::new())))
}

impl SubagentSupervisor {
    pub(crate) fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            notify: Arc::new(Notify::new()),
        }
    }

    fn lock_entries(&self) -> MutexGuard<'_, Vec<Arc<SubagentHandle>>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn spawn(
        &self,
        tool_name: &str,
        args: &Value,
        ctx: &ChildContext,
    ) -> Result<String, String> {
        validate_delegation_args(tool_name, args)?;
        let model_enabled = tool_name == "subagent";
        check_subagent_model_fields(args, model_enabled)?;
        if model_enabled && args.get("provider").is_some() {
            let p = args.get("provider").and_then(Value::as_str).unwrap_or("");
            let m = args.get("model").and_then(Value::as_str).unwrap_or("");
            if !ctx.allowed_routes.iter().any(|(rp, rm)| rp == p && rm == m) {
                return Err(format!(
                    "child LLM route \"{p}/{m}\" is not allowed for this Session"
                ));
            }
        }
        let owner = ctx.owner.as_str();
        {
            let entries = self.lock_entries();
            let active = entries
                .iter()
                .filter(|h| h.owner == owner)
                .filter(|h| h.data.lock().map(|d| d.running).unwrap_or(false))
                .count();
            if active >= MAX_ACTIVE_CHILDREN {
                return Err(format!(
                    "subagent limit reached (active child limit: {MAX_ACTIVE_CHILDREN}); wait for an existing child to finish or complete this work with the current agents"
                ));
            }
        }

        let n = self.next_id.fetch_add(1, Ordering::Relaxed);
        let id = format!("sa-{n}");
        let label = args
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("subagent task")
            .to_string();
        let prompt = args
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut initial_messages = if tool_name == "subagent_fork" {
            completed_turn_prefix(&ctx.parent_history)
        } else {
            Vec::new()
        };
        let chat_id = ChatId::new();
        let user_msg = ChatMessage::new(
            MessageId::new(),
            chat_id,
            Role::User,
            prompt,
            std::time::SystemTime::now(),
        )
        .map_err(|e| e.to_string())?;
        initial_messages.push(user_msg);

        let system_text = format!(
            "You are subagent {id} handling a delegated task for your parent agent. Work autonomously inside your working directory and finish with one concise, self-contained closing message that contains your complete result (your parent receives that closing message, not your intermediate steps). Do not spawn other subagents."
        );
        let handle = Arc::new(SubagentHandle {
            id: id.clone(),
            owner: owner.to_string(),
            label,
            chat_id,
            system_text,
            ctx: ctx.clone(),
            turn_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            turn_notify: Arc::new(Notify::new()),
            data: Mutex::new(SubData {
                running: true,
                inbox: Vec::new(),
                messages: initial_messages,
                stop_kind: "completed".to_string(),
                last_text: String::new(),
                notice_sent: false,
                turns: 0,
            }),
        });
        self.lock_entries().push(handle.clone());
        let notify = Arc::clone(&self.notify);
        tokio::spawn(run_worker(handle, notify));
        Ok(format!("started subagent {id}"))
    }

    pub(crate) fn list_agents(&self, args: &Value, owner: &str) -> Result<String, String> {
        validate_delegation_args("list_agents", args)?;
        let scope = args
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("children");
        let entries = self.lock_entries();
        let mut rows: Vec<AgentListRow> = Vec::new();
        for h in entries.iter().filter(|h| h.owner == owner) {
            let running = h.data.lock().map(|d| d.running).unwrap_or(false);
            rows.push(AgentListRow {
                id: h.id.clone(),
                label: h.label.clone(),
                running,
                parent: if scope == "descendants" {
                    Some(owner.to_string())
                } else {
                    None
                },
                depth: if scope == "descendants" {
                    Some(1)
                } else {
                    None
                },
            });
        }
        Ok(render_list_agents(scope, &rows))
    }

    pub(crate) fn send_message(
        &self,
        agent_id: &str,
        message: &str,
        owner: &str,
    ) -> Result<String, String> {
        validate_delegation_args(
            "send_message",
            &serde_json::json!({"agent_id": agent_id, "message": message}),
        )?;
        let handle = {
            let entries = self.lock_entries();
            entries.iter().find(|h| h.id == agent_id).cloned()
        };
        let Some(handle) = handle else {
            return Err(format!(
                "subagent \"{agent_id}\" has no supported continuation state and cannot be resumed; choose a different target"
            ));
        };
        if handle.owner != owner {
            return Err(format!(
                "subagent \"{agent_id}\" belongs to another parent session"
            ));
        }
        let start_new = {
            let mut d = handle
                .data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            d.inbox
                .push(format!("Agent {owner} sent a message: {message}"));
            let start = !d.running;
            if start {
                d.running = true;
                d.notice_sent = false;
                handle
                    .turn_cancel
                    .store(false, std::sync::atomic::Ordering::Relaxed);
            }
            start
        };
        if start_new {
            let h = Arc::clone(&handle);
            let notify = Arc::clone(&self.notify);
            tokio::spawn(run_worker(h, notify));
        }
        Ok(format!("message delivered to agent {agent_id}"))
    }

    pub(crate) fn interrupt(&self, agent_id: &str, owner: &str) -> Result<String, String> {
        validate_delegation_args(
            "interrupt_agent",
            &serde_json::json!({"agent_id": agent_id}),
        )?;
        if agent_id == owner {
            return Err(format!("agent \"{owner}\" cannot interrupt itself"));
        }
        let handle = {
            let entries = self.lock_entries();
            entries.iter().find(|h| h.id == agent_id).cloned()
        };
        if let Some(h) = handle {
            if h.owner != owner {
                return Err(format!(
                    "subagent \"{agent_id}\" is not a live descendant of agent \"{owner}\""
                ));
            }
            h.turn_cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            h.turn_notify.notify_waiters();
        }
        Ok(format!("interrupt requested for agent {agent_id}"))
    }

    pub(crate) fn take_settled_notices(&self, owner: &str) -> Vec<String> {
        let entries = self.lock_entries();
        let mut out = Vec::new();
        for h in entries.iter().filter(|h| h.owner == owner) {
            if let Ok(mut d) = h.data.lock() {
                if !d.running && !d.notice_sent {
                    d.notice_sent = true;
                    out.push(render_subagent_settlement(
                        &h.id,
                        &d.stop_kind,
                        &d.last_text,
                    ));
                }
            }
        }
        out
    }

    pub(crate) fn has_running_children(&self, owner: &str) -> bool {
        self.lock_entries()
            .iter()
            .filter(|h| h.owner == owner)
            .any(|h| h.data.lock().map(|d| d.running).unwrap_or(false))
    }

    pub(crate) fn cancel_all_for_owner(&self, owner: &str) {
        for h in self.lock_entries().iter().filter(|h| h.owner == owner) {
            h.turn_cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            h.turn_notify.notify_waiters();
        }
        self.notify.notify_waiters();
    }

    pub(crate) fn cancel_all(&self) {
        let handles: Vec<_> = self.lock_entries().iter().cloned().collect();
        for h in handles {
            h.turn_cancel.store(true, Ordering::Relaxed);
            h.turn_notify.notify_waiters();
        }
        self.notify.notify_waiters();
    }

    pub(crate) fn notify(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }
}

async fn run_worker(handle: Arc<SubagentHandle>, notify: Arc<Notify>) {
    for turn_idx in 0..MAX_TURNS_PER_WORKER {
        let pending_input: Vec<String> = {
            let mut d = handle
                .data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if handle.turn_cancel.load(Ordering::Relaxed) || (d.inbox.is_empty() && turn_idx > 0) {
                d.running = false;
                break;
            }
            std::mem::take(&mut d.inbox)
        };
        for text in pending_input {
            if let Ok(m) = ChatMessage::new(
                MessageId::new(),
                handle.chat_id,
                Role::User,
                text,
                std::time::SystemTime::now(),
            ) {
                if let Ok(mut d) = handle.data.lock() {
                    d.messages.push(m);
                }
            }
        }
        if let Ok(mut d) = handle.data.lock() {
            d.turns = d.turns.saturating_add(1);
        }
        let convo = handle
            .data
            .lock()
            .map(|d| d.messages.clone())
            .unwrap_or_default();
        let child_owner = format!("{}::{}", handle.owner, handle.id);
        let mut child_ctx = handle.ctx.clone();
        child_ctx.owner = child_owner.clone();
        let tools = child_offered_tools(child_ctx.mode);
        let result = run_child_agent_turn(
            &child_ctx,
            ChildTurnRequest {
                chat_id: handle.chat_id,
                convo,
                system_text: handle.system_text.clone(),
                tools,
                cancel: handle.turn_cancel.clone(),
                cancel_notify: handle.turn_notify.clone(),
                child_owner: child_owner.clone(),
            },
        )
        .await;

        cleanup_child_processes(&child_owner);
        {
            let mut d = handle
                .data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match result {
                Ok(out) => {
                    d.messages = out.messages;
                    d.last_text = out.text;
                    d.stop_kind = if out.cancelled {
                        "aborted".to_string()
                    } else if matches!(out.finish_reason.as_deref(), Some("length" | "max_tokens"))
                    {
                        "max-tokens".to_string()
                    } else {
                        "completed".to_string()
                    };
                }
                Err(e) => {
                    d.last_text = String::new();
                    d.stop_kind = "error".to_string();
                    tracing::debug!(subagent = %handle.id, error = %e, "subagent turn failed");
                }
            }
            // Only continue immediately when the active turn ended cleanly (not cancelled)
            let cancelled_turn = d.stop_kind == "aborted";
            d.running = !(cancelled_turn
                || d.inbox.is_empty()
                || turn_idx.saturating_add(1) >= MAX_TURNS_PER_WORKER);
        }
        if !handle.data.lock().map(|d| d.running).unwrap_or(false) {
            break;
        }
    }
    notify.notify_waiters();
}

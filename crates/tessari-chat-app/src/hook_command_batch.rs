//! Execution of trusted external command hooks for one hook event (bounded batch).

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use tessari_chat_infrastructure::plugins::hooks::{
    matcher_matches_entry, run_command_hook, CommandHookEntry, CommandHookResult, HookEvent,
    HookOutcome,
};
use tessari_chat_types::ChatId;

use crate::hook_runtime::{ActivePluginHooks, HookEventInput};

const COMMAND_BATCH_TIMEOUT_SECS: u64 = 15;

#[derive(Serialize)]
struct HookCommandStdin<'a> {
    #[serde(rename = "session_id")]
    session_id: String,
    #[serde(rename = "hook_event_name")]
    hook_event_name: &'a str,
    source: &'a str,
    trigger: &'a str,
    prompt: &'a str,
    #[serde(rename = "tool_name")]
    tool_name: &'a str,
    #[serde(rename = "tool_input")]
    tool_input: serde_json::Value,
    #[serde(rename = "tool_response")]
    tool_response: &'a str,
    cwd: String,
}

fn push_deny(out: &mut HookOutcome, reason: String) {
    if reason.trim().is_empty() {
        return;
    }
    match &mut out.deny_reason {
        Some(existing) => {
            existing.push('\n');
            existing.push_str(&reason);
        }
        None => out.deny_reason = Some(reason),
    }
}

fn command_result_outcome(
    plugin: &ActivePluginHooks,
    entry: &CommandHookEntry,
    event: HookEvent,
    res: CommandHookResult,
) -> HookOutcome {
    let mut out = HookOutcome::default();
    let mut downgraded = false;
    let deny_capable = matches!(
        event,
        HookEvent::PreToolUse | HookEvent::UserPromptSubmit | HookEvent::Stop
    );
    if let Some(d) = &res.deny_reason {
        if deny_capable {
            push_deny(&mut out, d.clone());
        } else {
            downgraded = true;
            out.downgraded = true;
            out.context_notes.push(format!("[plugin hook] {d}"));
        }
        out.emissions
            .push(tessari_chat_infrastructure::plugins::hooks::HookEmission {
                plugin_name: plugin.plugin_name.clone(),
                rule_id: entry.key.clone(),
                event: event.as_str().to_string(),
                kind: "blocked".to_string(),
                text: d.clone(),
            });
    } else if res.continue_false && deny_capable {
        let reason = format!("command hook {} requested stop (continue=false)", entry.key);
        push_deny(&mut out, reason.clone());
        out.emissions
            .push(tessari_chat_infrastructure::plugins::hooks::HookEmission {
                plugin_name: plugin.plugin_name.clone(),
                rule_id: entry.key.clone(),
                event: event.as_str().to_string(),
                kind: "blocked".to_string(),
                text: reason,
            });
    }
    for note in res.context_notes {
        if note.is_empty() {
            continue;
        }
        out.emissions
            .push(tessari_chat_infrastructure::plugins::hooks::HookEmission {
                plugin_name: plugin.plugin_name.clone(),
                rule_id: entry.key.clone(),
                event: event.as_str().to_string(),
                kind: "context".to_string(),
                text: note.clone(),
            });
        out.context_notes.push(note);
    }
    if let Some(msg) = res.system_message {
        if !msg.is_empty() {
            out.emissions
                .push(tessari_chat_infrastructure::plugins::hooks::HookEmission {
                    plugin_name: plugin.plugin_name.clone(),
                    rule_id: entry.key.clone(),
                    event: event.as_str().to_string(),
                    kind: "notice".to_string(),
                    text: msg.clone(),
                });
            out.notices.push(msg);
        }
    }
    let ran = res.exit_code.is_some() || res.error.is_some();
    if ran {
        out.audit
            .push(tessari_chat_infrastructure::plugins::hooks::HookAuditItem {
                plugin_name: plugin.plugin_name.clone(),
                rule_id: entry.key.clone(),
                event: event.as_str().to_string(),
                matched: res.deny_reason.is_some()
                    || !out.context_notes.is_empty()
                    || !out.notices.is_empty(),
                downgraded,
                action_summary: "command".to_string(),
                error: res.error,
            });
    }
    out
}

pub(crate) async fn run_matching_commands(
    plugins: &[ActivePluginHooks],
    chat_id: ChatId,
    input: &HookEventInput,
) -> Vec<HookOutcome> {
    let subject = match input.event {
        HookEvent::PreToolUse | HookEvent::PostToolUse => input.tool_name.as_str(),
        HookEvent::SessionStart => input.session_source.as_str(),
        HookEvent::PreCompact => input.trigger.as_str(),
        HookEvent::UserPromptSubmit | HookEvent::Stop => {
            if input.tool_name.is_empty() {
                input.session_source.as_str()
            } else {
                input.tool_name.as_str()
            }
        }
    };
    let mut targets: Vec<(&ActivePluginHooks, &CommandHookEntry)> = Vec::new();
    for plugin in plugins {
        for entry in &plugin.command_hooks {
            if entry.event == input.event && matcher_matches_entry(entry, subject) {
                targets.push((plugin, entry));
            }
        }
    }
    let mut outcomes = Vec::new();
    if targets.is_empty() {
        return outcomes;
    }
    let tool_input: serde_json::Value =
        serde_json::from_str(&input.tool_input_json).unwrap_or(serde_json::Value::Null);
    let stdin = HookCommandStdin {
        session_id: chat_id.to_string(),
        hook_event_name: input.event.as_str(),
        source: &input.session_source,
        trigger: &input.trigger,
        prompt: &input.prompt,
        tool_name: &input.tool_name,
        tool_input,
        tool_response: &input.tool_output,
        cwd: input.cwd.to_string_lossy().into_owned(),
    };
    let Ok(stdin_json) = serde_json::to_string(&stdin) else {
        return outcomes;
    };
    let base_env: BTreeMap<String, String> = std::env::vars().collect();
    let batch = async {
        for (plugin, entry) in targets {
            let res = run_command_hook(
                entry,
                &plugin.plugin_root,
                &plugin.data_dir,
                &input.cwd,
                &stdin_json,
                &base_env,
            )
            .await;
            outcomes.push(command_result_outcome(plugin, entry, input.event, res));
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(COMMAND_BATCH_TIMEOUT_SECS), batch).await;
    outcomes
}

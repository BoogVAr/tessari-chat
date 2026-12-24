//! dsh `get_goal`/`create_goal`/`update_goal` tool execution.

use serde_json::Value;

use super::args_validate::validate_tool_args;
use super::goal_tools::spec_and_keys;
use super::goal_types::{
    bump_revision, expect_current, matching_goal_round, next_goal_id, ok_outcome,
    render_goal_round_prompt, render_wrapup_context, transition_error, BlockReason, Goal, Phase,
    SessionGoal, BLOCKED_AFTER_ROUNDS, DEFAULT_MAX_GOAL_ROUNDS, MAX_SAFE_INTEGER,
};

pub use super::goal_types::{
    shared_goal_store, GoalAuthority, GoalRoundStart, GoalStore, GoalToolOutcome,
};

fn has_text(v: Option<&Value>) -> bool {
    v.and_then(Value::as_str).is_some_and(|s| !s.is_empty())
}

fn has_round_cap(v: Option<&Value>) -> bool {
    v.and_then(Value::as_f64).is_some_and(|n| n != 0.0)
}

fn positive_safe_u64(v: &Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        return (n >= 1).then_some(n);
    }
    let f = v.as_f64()?;
    if !f.is_finite() || f.fract() != 0.0 || f < 1.0 || f > MAX_SAFE_INTEGER {
        return None;
    }
    format!("{f:.0}").parse::<u64>().ok()
}

fn goal_ref(args: &Value) -> Result<(String, u64), String> {
    let id = args.get("goal_id").and_then(Value::as_str).unwrap_or("");
    let rev = args
        .get("revision")
        .and_then(positive_safe_u64)
        .unwrap_or(0);
    if id.is_empty() || id != id.trim() || rev == 0 {
        return Err(
            "goal_id must be non-empty and revision must be a positive safe integer".to_string(),
        );
    }
    Ok((id.to_string(), rev))
}

fn require_direct_human(authority: &GoalAuthority) -> Result<(), String> {
    match authority {
        GoalAuthority::DirectHuman => Ok(()),
        GoalAuthority::GoalRound { .. } => {
            Err("this goal operation requires a direct human turn on a top-level agent".to_string())
        }
    }
}

fn edit_goal(
    st: &mut SessionGoal,
    args: &Value,
    ref_id: &str,
    ref_rev: u64,
) -> Result<GoalToolOutcome, String> {
    let mut cur = expect_current(st, ref_id, ref_rev)?;
    let new_obj = has_text(args.get("objective"));
    let new_cap = has_round_cap(args.get("max_goal_rounds"));
    if !new_obj && !new_cap {
        return Err("goal edit requires objective and/or maxGoalRounds".to_string());
    }
    if new_obj {
        let raw = args.get("objective").and_then(Value::as_str).unwrap_or("");
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("goal objective must be a non-empty string".to_string());
        }
        cur.objective = trimmed.to_string();
    }
    if new_cap {
        let cap = args
            .get("max_goal_rounds")
            .and_then(positive_safe_u64)
            .ok_or_else(|| "maxGoalRounds must be a positive safe integer".to_string())?;
        cur.max_goal_rounds = cap;
    }
    bump_revision(&mut cur);
    st.current = Some(cur);
    Ok(ok_outcome(st))
}

pub fn execute_goal_tool(
    name: &str,
    args: &Value,
    session_key: &str,
    authority: GoalAuthority,
    store: &GoalStore,
) -> Result<GoalToolOutcome, String> {
    let (schema, keys) = spec_and_keys(name).ok_or_else(|| format!("unknown tool: {name}"))?;
    validate_tool_args(&schema, args, keys, None)?;

    match name {
        "get_goal" => Ok(GoalToolOutcome {
            text: store.view_json(session_key),
            deferred_notice: None,
        }),
        "create_goal" => store.with_session(session_key, |st| {
            require_direct_human(&authority)?;
            let raw_obj = args.get("objective").and_then(Value::as_str).unwrap_or("");
            let objective = raw_obj.trim();
            if objective.is_empty() {
                return Err("goal objective must be a non-empty string".to_string());
            }
            let max_rounds = match args.get("max_goal_rounds") {
                None => DEFAULT_MAX_GOAL_ROUNDS,
                Some(v) => positive_safe_u64(v)
                    .ok_or_else(|| "maxGoalRounds must be a positive safe integer".to_string())?,
            };
            if let Some(existing) = &st.current {
                if existing.phase != Phase::Complete {
                    return Err(format!(
                        "goal \"{}\" already exists with phase \"{}\"",
                        existing.id,
                        existing.phase.as_str()
                    ));
                }
            }
            st.current = Some(Goal {
                id: next_goal_id(),
                revision: 1,
                objective: objective.to_string(),
                phase: Phase::Active,
                rounds_started: 0,
                max_goal_rounds: max_rounds,
                blocked_reason: None,
            });
            st.activation_armed = true;
            Ok(ok_outcome(st))
        }),
        "update_goal" => {
            let (ref_id, ref_rev) = goal_ref(args)?;
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            store.with_session(session_key, |st| match action {
                "edit" => {
                    require_direct_human(&authority)?;
                    if has_text(args.get("blocked_reason")) {
                        return Err("blocked_reason is valid only with action blocked".to_string());
                    }
                    edit_goal(st, args, &ref_id, ref_rev)
                }
                "pause" | "resume" => {
                    require_direct_human(&authority)?;
                    if has_text(args.get("objective"))
                        || has_round_cap(args.get("max_goal_rounds"))
                        || has_text(args.get("blocked_reason"))
                    {
                        return Err("objective and max_goal_rounds are valid only with action edit; blocked_reason is valid only with action blocked".to_string());
                    }
                    if action == "resume" {
                        if let Some(cur) = &st.current {
                            if cur.id == ref_id
                                && cur.revision == ref_rev
                                && cur.phase == Phase::Paused
                            {
                                return Err("the model cannot resume a paused goal; the user must resume it".to_string());
                            }
                        }
                    }
                    let mut cur = expect_current(st, &ref_id, ref_rev)?;
                    if action == "pause" {
                        if cur.phase != Phase::Active {
                            return Err(transition_error(&cur, "pause", &["active"]));
                        }
                        cur.phase = Phase::Paused;
                        bump_revision(&mut cur);
                        st.activation_armed = false;
                    } else {
                        if !matches!(cur.phase, Phase::Active | Phase::Paused | Phase::Blocked) {
                            return Err(transition_error(
                                &cur,
                                "resume",
                                &["active", "paused", "blocked"],
                            ));
                        }
                        if cur.phase == Phase::Active && st.activation_armed {
                            return Err(format!("goal \"{}\" is already active and armed", cur.id));
                        }
                        if cur.rounds_started >= cur.max_goal_rounds {
                            return Err(format!(
                                "goal \"{}\" exhausted {} goal rounds; increase maxGoalRounds before resuming",
                                cur.id, cur.max_goal_rounds
                            ));
                        }
                        cur.phase = Phase::Active;
                        bump_revision(&mut cur);
                        st.activation_armed = true;
                    }
                    st.current = Some(cur);
                    Ok(ok_outcome(st))
                }
                "complete" | "blocked" => {
                    let is_goal_round = match authority {
                        GoalAuthority::DirectHuman => false,
                        GoalAuthority::GoalRound { .. } => {
                            if !matching_goal_round(st, &authority) {
                                return Err("complete and blocked require a direct human turn or the current goal round".to_string());
                            }
                            true
                        }
                    };
                    if has_text(args.get("objective")) || has_round_cap(args.get("max_goal_rounds")) {
                        return Err("objective and max_goal_rounds are valid only with action edit".to_string());
                    }
                    if action == "complete" && has_text(args.get("blocked_reason")) {
                        return Err("blocked_reason is valid only with action blocked".to_string());
                    }
                    let raw_reason = args.get("blocked_reason").and_then(Value::as_str);
                    if action == "blocked" && raw_reason.map(str::trim).unwrap_or("").is_empty() {
                        return Err("blocked_reason is required with action blocked".to_string());
                    }
                    if action == "blocked" && is_goal_round {
                        if let Some(cur) = &st.current {
                            if cur.rounds_started < BLOCKED_AFTER_ROUNDS {
                                return Err(format!(
                                    "blocked requires at least {BLOCKED_AFTER_ROUNDS} consecutive goal rounds; current round is {}",
                                    cur.rounds_started
                                ));
                            }
                        }
                    }
                    let mut cur = expect_current(st, &ref_id, ref_rev)?;
                    if action == "complete" {
                        if !matches!(cur.phase, Phase::Active | Phase::Paused | Phase::Blocked) {
                            return Err(transition_error(
                                &cur,
                                "complete",
                                &["active", "paused", "blocked"],
                            ));
                        }
                        cur.phase = Phase::Complete;
                        bump_revision(&mut cur);
                        st.activation_armed = false;
                        st.current = Some(cur.clone());
                        let mut outcome = ok_outcome(st);
                        if is_goal_round {
                            outcome.deferred_notice =
                                Some(render_wrapup_context(&cur.objective, None));
                        }
                        return Ok(outcome);
                    }
                    if cur.phase != Phase::Active {
                        return Err(transition_error(&cur, "block", &["active"]));
                    }
                    let reason_text = raw_reason.unwrap_or("").trim().to_string();
                    cur.phase = Phase::Blocked;
                    cur.blocked_reason = Some(BlockReason {
                        code: "model-reported".to_string(),
                        message: reason_text,
                    });
                    bump_revision(&mut cur);
                    st.activation_armed = false;
                    st.current = Some(cur.clone());
                    let mut outcome = ok_outcome(st);
                    if is_goal_round {
                        outcome.deferred_notice = Some(render_wrapup_context(
                            &cur.objective,
                            raw_reason,
                        ));
                    }
                    Ok(outcome)
                }
                _ => Err(format!("unknown action: {action}")),
            })
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

pub fn start_next_goal_round(session_key: &str, store: &GoalStore) -> Option<GoalRoundStart> {
    store
        .with_session(session_key, |st| {
            let activation_armed = st.activation_armed;
            let Some(cur) = st.current.as_mut() else {
                return Ok(None);
            };
            if cur.phase != Phase::Active
                || !activation_armed
                || cur.rounds_started >= cur.max_goal_rounds
            {
                return Ok(None);
            }
            cur.rounds_started = cur.rounds_started.saturating_add(1);
            Ok(Some(GoalRoundStart {
                goal_id: cur.id.clone(),
                revision: cur.revision,
                round: cur.rounds_started,
                prompt: render_goal_round_prompt(
                    &cur.objective,
                    cur.rounds_started,
                    cur.max_goal_rounds,
                ),
            }))
        })
        .ok()
        .flatten()
}

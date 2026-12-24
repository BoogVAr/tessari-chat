//! Session goal state, store and verbatim dsh goal prompt/value renderers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const DEFAULT_MAX_GOAL_ROUNDS: u64 = 256;
pub(crate) const BLOCKED_AFTER_ROUNDS: u64 = 3;
pub(crate) const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalAuthority {
    DirectHuman,
    GoalRound {
        goal_id: String,
        revision: u64,
        round: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalToolOutcome {
    pub text: String,
    pub deferred_notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalRoundStart {
    pub goal_id: String,
    pub revision: u64,
    pub round: u64,
    pub prompt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Active,
    Paused,
    Blocked,
    Complete,
}

impl Phase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Blocked => "blocked",
            Self::Complete => "complete",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct BlockReason {
    pub(crate) code: String,
    pub(crate) message: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Goal {
    pub(crate) id: String,
    pub(crate) revision: u64,
    pub(crate) objective: String,
    pub(crate) phase: Phase,
    pub(crate) rounds_started: u64,
    pub(crate) max_goal_rounds: u64,
    pub(crate) blocked_reason: Option<BlockReason>,
}

#[derive(Debug, Default)]
pub(crate) struct SessionGoal {
    pub(crate) current: Option<Goal>,
    pub(crate) activation_armed: bool,
}

pub struct GoalStore {
    inner: Mutex<Vec<(String, SessionGoal)>>,
}

impl Default for GoalStore {
    fn default() -> Self {
        Self::new()
    }
}

impl GoalStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Vec::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<(String, SessionGoal)>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn with_session<T>(
        &self,
        key: &str,
        f: impl FnOnce(&mut SessionGoal) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut all = self.lock();
        let idx = match all.iter().position(|(k, _)| k == key) {
            Some(i) => i,
            None => {
                all.push((key.to_string(), SessionGoal::default()));
                all.len() - 1
            }
        };
        f(&mut all[idx].1)
    }

    pub(crate) fn view_json(&self, key: &str) -> String {
        let all = self.lock();
        match all.iter().find(|(k, _)| k == key) {
            Some((_, st)) => goal_value_json(st.current.as_ref(), st.activation_armed),
            None => goal_value_json(None, false),
        }
    }
}

static STORE: OnceLock<GoalStore> = OnceLock::new();

pub fn shared_goal_store() -> &'static GoalStore {
    STORE.get_or_init(GoalStore::new)
}

pub(crate) fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

fn goal_value_json(current: Option<&Goal>, activation_armed: bool) -> String {
    let activation = if activation_armed {
        "armed"
    } else {
        "disarmed"
    };
    let Some(g) = current else {
        return "{\"goal\":null}".to_string();
    };
    let blocked = match &g.blocked_reason {
        Some(br) => format!(
            ",\"blockedReason\":{{\"code\":{},\"message\":{}}}",
            json_str(&br.code),
            json_str(&br.message)
        ),
        None => String::new(),
    };
    format!(
        "{{\"goal\":{{\"id\":{},\"revision\":{},\"objective\":{},\"phase\":{},\"roundsStarted\":{},\"maxGoalRounds\":{}{blocked}}},\"activation\":{}}}",
        json_str(&g.id),
        g.revision,
        json_str(&g.objective),
        json_str(g.phase.as_str()),
        g.rounds_started,
        g.max_goal_rounds,
        json_str(activation),
    )
}

pub(crate) fn render_goal_round_prompt(
    objective: &str,
    round: u64,
    max_goal_rounds: u64,
) -> String {
    format!(
        "<goal_round>\nObjective: {}\nRound: {round}/{max_goal_rounds}\n\nContinue working toward the objective in this same session. Treat the current workspace, tool results, and durable session state as authoritative; inspect them instead of assuming earlier narration is still current. Make concrete progress and verify the result. Before claiming completion, gather evidence that the whole objective is achieved, read the current goal, and mark it complete. If work remains, leave the goal active for the next round. Follow the configured goal-tool policy before reporting a blocker.\n</goal_round>",
        json_str(objective)
    )
}

pub(crate) fn render_wrapup_context(objective: &str, blocked_reason: Option<&str>) -> String {
    let heading = format!("Objective: {}\n", json_str(objective));
    match blocked_reason {
        None => format!(
            "<goal_complete>\n{heading}The goal is marked complete and this autonomous run is ending. Write the closing message to the user now: state the outcome, summarize what was done and how it was verified, and point to the concrete results (files, commits, or other artifacts). Report only what earlier rounds and tool results in this session actually establish; when a detail is not in the session, say so instead of inventing it. Note anything the user should review or do next. Address the user directly. Do not call any more tools in this run; further work waits for the user's next instruction.\n</goal_complete>"
        ),
        Some(reason) => format!(
            "<goal_blocked>\n{heading}Blocked: {}\nThe goal is marked blocked and this autonomous run is ending. Write the closing message to the user now: state what has been completed so far, describe the concrete blocking condition and what you tried, and say exactly what you need from the user to continue. Report only what earlier rounds and tool results in this session actually establish; when a detail is not in the session, say so instead of inventing it. Address the user directly. Do not call any more tools in this run; further work waits for the user's next instruction.\n</goal_blocked>",
            json_str(reason)
        ),
    }
}

pub(crate) fn ok_outcome(st: &SessionGoal) -> GoalToolOutcome {
    GoalToolOutcome {
        text: goal_value_json(st.current.as_ref(), st.activation_armed),
        deferred_notice: None,
    }
}

pub(crate) fn bump_revision(cur: &mut Goal) {
    cur.revision = cur.revision.saturating_add(1);
}

pub(crate) fn matching_goal_round(st: &SessionGoal, authority: &GoalAuthority) -> bool {
    let Some(cur) = &st.current else {
        return false;
    };
    match authority {
        GoalAuthority::GoalRound {
            goal_id,
            revision,
            round,
        } => goal_id == &cur.id && *revision == cur.revision && *round == cur.rounds_started,
        GoalAuthority::DirectHuman => false,
    }
}

pub(crate) fn expect_current(st: &SessionGoal, ref_id: &str, ref_rev: u64) -> Result<Goal, String> {
    let Some(cur) = &st.current else {
        return Err("no current goal".to_string());
    };
    if cur.id != ref_id || cur.revision != ref_rev {
        return Err(format!(
            "stale goal ref \"{ref_id}\" revision {ref_rev}; current is \"{}\" revision {}",
            cur.id, cur.revision
        ));
    }
    Ok(cur.clone())
}

pub(crate) fn transition_error(cur: &Goal, operation: &str, allowed: &[&str]) -> String {
    format!(
        "cannot {operation} goal \"{}\" from phase \"{}\"; expected {}",
        cur.id,
        cur.phase.as_str(),
        allowed.join(" or ")
    )
}

pub(crate) fn next_goal_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(
        "goal-{:016x}{:016x}",
        nanos,
        seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
    )
}

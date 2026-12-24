//! Pure per-turn agent loop policy modeled on Strata's DSH repeat reminder,
//! `ProgressGuard`, `tool-fix` recovery budget and tool preset mode rules.

use std::collections::{HashMap, VecDeque};

use tessari_chat_core::engines::ToolSpec;
use tessari_chat_ui::ComposerMode;

/// One tool call produced by a model round (`id` is never empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoundCall {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) arguments: String,
}

/// Result of streaming one model round.
#[derive(Debug)]
pub(crate) struct RoundOutcome {
    pub(crate) text: String,
    pub(crate) calls: Vec<RoundCall>,
    pub(crate) unread: bool,
    pub(crate) finish_reason: Option<String>,
    pub(crate) prompt_tokens: u64,
    pub(crate) completion_tokens: u64,
}

pub(crate) const ABSOLUTE_MAX_ROUNDS: u32 = 64;
const REPEATED_RESULT_LIMIT: u32 = 4;
const STEPS_WITHOUT_PROGRESS: u32 = 12;
const RECENT_RESULTS_CAP: usize = 64;
const MAX_RECOVERY_PROMPTS: u32 = 2;
const MAX_TOOL_FIXES: u32 = 2;
const GENTLE_REMINDER: &str = "You are repeating the exact same tool call with identical arguments. Carefully analyze the previous result before calling again: if the task is not complete, try a different approach or different arguments instead of repeating the call.";
const UNREAD_CORRECTION: &str = "Tool error: your tool call could not be read (it was cut off or not complete), so nothing was run. Write the whole call again, or answer in plain text.";
const CUTOFF_NUDGE: &str = "Your last reply was cut off by the output limit before it was finished. Carry on from where it stopped without repeating what you already wrote, and keep your thinking short.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopStop {
    RepeatedWork,
    NoProgress,
    RoundCeiling,
    ToolFixLimit,
    RecoveryLimit,
}

impl LoopStop {
    pub(crate) fn note(self) -> String {
        match self {
            Self::RepeatedWork => "The assistant kept getting the same tool result, so the run stopped. The work is kept. Say \"continue\" with the next step.".to_string(),
            Self::NoProgress => "The assistant went several steps without a new result, so the run stopped. The work is kept. Say \"continue\" with the next step.".to_string(),
            Self::RoundCeiling => format!("Stopped after {ABSOLUTE_MAX_ROUNDS} tool rounds as a safety limit. The work so far is kept. Say \"continue\" to go on, or narrow the request."),
            Self::ToolFixLimit => "The model wrote tool calls that could not be run, twice in a row, so the turn stopped. Nothing was run for those calls. Send your message again, or choose another model.".to_string(),
            Self::RecoveryLimit => "Stopped after two attempts to recover the reply. Any work already finished is kept. Say \"continue\" to go on.".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecoveryDecision {
    Nudge(String),
    Stop(LoopStop),
}

pub(crate) fn canonical_args_key(arguments: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(arguments) {
        Ok(value) => {
            let mut out = String::with_capacity(arguments.len());
            write_canonical(&value, &mut out);
            out
        }
        Err(_) => arguments.trim().to_string(),
    }
}

fn write_canonical(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (idx, key) in keys.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                if let Ok(quoted) = serde_json::to_string(key) {
                    out.push_str(&quoted);
                }
                out.push(':');
                if let Some(v) = map.get(*key) {
                    write_canonical(v, out);
                }
            }
            out.push('}');
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

pub(crate) fn is_tool_error_result(name: &str, output: &str) -> bool {
    if output.starts_with("error:") {
        return true;
    }
    if name == "run_command" {
        if let Some(last) = output.lines().rev().find(|l| !l.trim().is_empty()) {
            let trimmed = last.trim();
            if let Some(code) = trimmed
                .strip_prefix("[exit ")
                .and_then(|r| r.strip_suffix(']'))
            {
                return code.trim() != "0";
            }
        }
    }
    false
}

fn edit_distance(a: &str, b: &str) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len().abs_diff(bc.len()) > 3 {
        return usize::MAX;
    }
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    let mut cur = vec![0usize; bc.len() + 1];
    for (i, &ca) in ac.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &cb) in bc.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[bc.len()]
}

pub(crate) fn no_such_tool_correction(name: &str, declared: &[String]) -> String {
    let list = if declared.is_empty() {
        "(none)".to_string()
    } else {
        declared.join(", ")
    };
    let mut line = format!(
        "Tool error: no such tool: {name}. Nothing was run. The tools you can call are: {list}."
    );
    let needle = name.trim().to_ascii_lowercase();
    let mut best: Option<(usize, &str)> = None;
    for candidate in declared {
        let distance = edit_distance(&needle, &candidate.to_ascii_lowercase());
        if distance <= 2 && best.map(|(d, _)| distance < d).unwrap_or(true) {
            best = Some((distance, candidate.as_str()));
        }
    }
    if let Some((_, closest)) = best {
        line.push_str(&format!(" Did you mean {closest}?"));
    }
    line
}

pub(crate) fn offered_tools_for_mode(mode: ComposerMode) -> Vec<ToolSpec> {
    let specs = tessari_chat_infrastructure::tools::tool_specs();
    match mode {
        ComposerMode::ChatOnly => Vec::new(),
        ComposerMode::ReadOnly => specs
            .into_iter()
            .filter(|spec| tessari_chat_infrastructure::tools::is_read_only(&spec.name))
            .collect(),
        ComposerMode::AskFirst | ComposerMode::Auto => specs,
    }
}

pub(crate) fn agent_system_prompt_for(
    mode: ComposerMode,
    working_dir: Option<&str>,
) -> Option<String> {
    if mode == ComposerMode::ChatOnly {
        return None;
    }
    let os_line = if cfg!(target_os = "macos") {
        "This computer runs macOS and the shell tool is a Unix shell. There is no need to check which system this is."
    } else if cfg!(target_os = "windows") {
        "This computer runs Windows and the shell tool is PowerShell. There is no need to check which system this is."
    } else {
        "This computer runs Linux and the shell tool is a Unix shell. There is no need to check which system this is."
    };
    let mut parts = vec![
        format!("You are a helpful assistant that can work on this computer through your tools.\n\n{os_line}"),
        "Answer directly and briefly; use a tool only when needed. Use plain words, not tool names or jargon.".to_string(),
        "Read a file before editing it and prefer small edits to rewrites. Use list_files, find_files and search_in_files for files; use run_command to run programs. Do not narrate each single tool call. On multi-step tasks, track 3–5 stages with todo_write. When the work is done, always end with a short written answer for the person: what you did and what you found. Never end a turn right after a tool result.".to_string(),
        "For skills, call list_skills for exact skill names, then read_skill_ref (its file parameter defaults to SKILL.md). Never guess skill or tool names. On failure, state what went wrong in one sentence and what you will try next. Never claim undone work. Reply in the user's language.".to_string(),
    ];
    if let Some(dir) = working_dir.filter(|d| !d.trim().is_empty()) {
        parts.insert(1, format!("Your working directory is {dir}. Relative file paths resolve inside it; you do not need to keep asking for it."));
    }
    if mode == ComposerMode::ReadOnly {
        parts.push("You are in Read only mode: inspect and answer, never modify files or run commands — write tools are not available.".to_string());
    }
    Some(parts.join("\n\n"))
}

pub(crate) struct LoopGuard {
    chain_key: Option<String>,
    chain_count: u32,
    recent_results: VecDeque<String>,
    since_new: HashMap<String, u32>,
    without_progress: u32,
    progressed_step: bool,
    repeated_step: bool,
    recovery_prompts: u32,
    consecutive_tool_fixes: u32,
}

impl Default for LoopGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopGuard {
    pub(crate) fn new() -> Self {
        Self {
            chain_key: None,
            chain_count: 0,
            recent_results: VecDeque::new(),
            since_new: HashMap::new(),
            without_progress: 0,
            progressed_step: false,
            repeated_step: false,
            recovery_prompts: 0,
            consecutive_tool_fixes: 0,
        }
    }

    pub(crate) fn observe_call(&mut self, name: &str, arguments: &str) -> Option<String> {
        let key = format!("{name}\u{0}{}", canonical_args_key(arguments));
        self.chain_count = if self.chain_key.as_deref() == Some(key.as_str()) {
            self.chain_count.saturating_add(1)
        } else {
            self.chain_key = Some(key);
            1
        };
        match self.chain_count {
            3 => Some(GENTLE_REMINDER.to_string()),
            5 | 8 => {
                let canonical = canonical_args_key(arguments);
                let preview: String = canonical.chars().take(500).collect();
                let suffix = if canonical.chars().count() > 500 {
                    format!("… (+{} more chars)", canonical.chars().count() - 500)
                } else {
                    String::new()
                };
                Some(format!(
                    "Repeated tool call detected:\n- tool: {name}\n- consecutive_calls: {}\n- arguments: {preview}{suffix}\nThe repeated calls are not making progress. Do not call this tool with these exact arguments again. Inspect the latest result and choose a different action, different arguments, or finish the task if enough evidence has been gathered.",
                    self.chain_count
                ))
            }
            _ => None,
        }
    }

    pub(crate) fn observe_result(&mut self, name: &str, args: &str, is_error: bool, output: &str) {
        let canonical_args = canonical_args_key(args);
        let fp = serde_json::to_string(&(is_error, name, canonical_args.as_str(), output))
            .unwrap_or_default();
        let seen = self.recent_results.iter().any(|k| k == &fp);
        self.recent_results.retain(|k| k != &fp);
        self.recent_results.push_back(fp.clone());
        while self.recent_results.len() > RECENT_RESULTS_CAP {
            self.recent_results.pop_front();
        }
        if !seen && !is_error {
            self.since_new.clear();
            self.since_new.insert(fp, 1);
            self.without_progress = 0;
            self.progressed_step = true;
            self.repeated_step = false;
        } else {
            let next = self
                .since_new
                .get(&fp)
                .copied()
                .unwrap_or(0)
                .saturating_add(1);
            self.since_new.insert(fp, next);
            if next >= REPEATED_RESULT_LIMIT {
                self.repeated_step = true;
            }
        }
        if !is_error {
            self.consecutive_tool_fixes = 0;
        }
    }

    pub(crate) fn end_step(&mut self) -> Option<LoopStop> {
        if self.repeated_step && !self.progressed_step {
            return Some(LoopStop::RepeatedWork);
        }
        if !self.progressed_step {
            self.without_progress = self.without_progress.saturating_add(1);
        }
        self.progressed_step = false;
        self.repeated_step = false;
        if self.without_progress >= STEPS_WITHOUT_PROGRESS {
            Some(LoopStop::NoProgress)
        } else {
            None
        }
    }

    pub(crate) fn request_recovery(&mut self, unread: bool) -> RecoveryDecision {
        if unread && self.consecutive_tool_fixes >= MAX_TOOL_FIXES {
            return RecoveryDecision::Stop(LoopStop::ToolFixLimit);
        }
        if self.recovery_prompts >= MAX_RECOVERY_PROMPTS {
            return RecoveryDecision::Stop(LoopStop::RecoveryLimit);
        }
        self.recovery_prompts = self.recovery_prompts.saturating_add(1);
        if unread {
            self.consecutive_tool_fixes = self.consecutive_tool_fixes.saturating_add(1);
            RecoveryDecision::Nudge(UNREAD_CORRECTION.to_string())
        } else {
            RecoveryDecision::Nudge(CUTOFF_NUDGE.to_string())
        }
    }
}

#[cfg(test)]
mod tests;

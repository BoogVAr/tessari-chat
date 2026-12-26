//! Generic declarative hook schema, strict key validation and budgets.

use regex::{Regex, RegexBuilder};
use serde_json::Value;

use super::model_condition::{check_keys, parse_condition, req_str, valid_flag_name};

pub const MAX_RULES_PER_PLUGIN: usize = 128;
pub const MAX_COND_DEPTH: usize = 4;
pub const MAX_COND_NODES: usize = 32;
pub const MAX_ACTIONS_PER_RULE: usize = 4;
pub const MAX_PATTERN_LEN: usize = 512;
pub const MAX_INPUT_CHARS: usize = 65_536;
pub const MAX_CONTEXT_INJECT_CHARS: usize = 10_000;
pub const MAX_SESSION_FLAGS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    SessionStart,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    PreCompact,
    Stop,
}

impl HookEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
            Self::PreCompact => "PreCompact",
            Self::Stop => "Stop",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "SessionStart" => Some(Self::SessionStart),
            "UserPromptSubmit" => Some(Self::UserPromptSubmit),
            "PreToolUse" => Some(Self::PreToolUse),
            "PostToolUse" => Some(Self::PostToolUse),
            "PreCompact" => Some(Self::PreCompact),
            "Stop" => Some(Self::Stop),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HookFailurePolicy {
    #[default]
    Continue,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    Prompt,
    ToolInput,
    ToolOutput,
    Context,
    Cwd,
    FilePath,
    Command,
    LastAssistantMessage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchOp {
    Contains,
    Equals,
    Prefix,
    Suffix,
    Regex,
    Wildcard,
}

#[derive(Debug, Clone)]
pub enum Condition {
    TextMatches {
        field: TextField,
        op: MatchOp,
        pattern: String,
        regex: Option<Regex>,
        ignore_case: bool,
        min_chars: Option<usize>,
    },
    ToolIs {
        names: Vec<String>,
    },
    SkillLoaded {
        name: String,
    },
    SkillRefLoaded {
        skill: String,
        ref_name: String,
    },
    FileExists {
        path: String,
    },
    FileContains {
        path: String,
        pattern: String,
        ignore_case: bool,
        regex: Option<Regex>,
    },
    EnvIsSet {
        name: String,
    },
    EnvEquals {
        name: String,
        value: String,
    },
    ModeIs {
        mode: String,
    },
    ContextPctGte {
        percent: u32,
    },
    FlagSet {
        flag: String,
    },
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
}

#[derive(Debug, Clone)]
pub enum HookAction {
    InjectContext { text: String },
    Deny { reason: String },
    Notify { text: String },
    SetFlag { flag: String },
    ClearFlag { flag: String },
}

#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub id: String,
    pub event: HookEvent,
    pub matcher: Option<Regex>,
    pub enabled_in_file: bool,
    pub when: Condition,
    pub then: Vec<HookAction>,
    pub on_failure: HookFailurePolicy,
}

fn build_matcher(pattern: &str) -> Result<Regex, String> {
    if pattern.chars().count() > MAX_PATTERN_LEN {
        return Err(format!("matcher exceeds {MAX_PATTERN_LEN} chars budget"));
    }
    RegexBuilder::new(&format!("^(?:{pattern})$"))
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .map_err(|e| format!("invalid matcher regex: {e}"))
}

fn parse_action(v: &Value) -> Result<HookAction, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "action must be an object".to_string())?;
    match req_str(obj, "type")? {
        "inject_context" => {
            check_keys(obj, &["type", "text"])?;
            Ok(HookAction::InjectContext {
                text: req_str(obj, "text")?.to_string(),
            })
        }
        "deny" => {
            check_keys(obj, &["type", "reason"])?;
            Ok(HookAction::Deny {
                reason: req_str(obj, "reason")?.to_string(),
            })
        }
        "notify" => {
            check_keys(obj, &["type", "text"])?;
            Ok(HookAction::Notify {
                text: req_str(obj, "text")?.to_string(),
            })
        }
        "set_flag" | "clear_flag" => {
            check_keys(obj, &["type", "flag"])?;
            let f = req_str(obj, "flag")?;
            if !valid_flag_name(f) {
                return Err(format!("invalid session flag name '{f}'"));
            }
            if v.get("type").and_then(Value::as_str) == Some("set_flag") {
                Ok(HookAction::SetFlag {
                    flag: f.to_string(),
                })
            } else {
                Ok(HookAction::ClearFlag {
                    flag: f.to_string(),
                })
            }
        }
        other => Err(format!("unknown action type '{other}'")),
    }
}

fn parse_one_rule(v: &Value, idx: usize) -> Result<CompiledRule, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "rule must be an object".to_string())?;
    check_keys(
        obj,
        &[
            "id",
            "event",
            "on",
            "matcher",
            "when",
            "condition",
            "then",
            "actions",
            "enabled",
            "onFailure",
        ],
    )?;
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("rule-{idx}"));
    if id.chars().count() > 128 || id.chars().any(|c| c.is_control()) {
        return Err(format!("invalid rule id '{id}'"));
    }
    let ev_s = obj
        .get("event")
        .or_else(|| obj.get("on"))
        .and_then(Value::as_str)
        .ok_or_else(|| "rule 'event' (or 'on') missing".to_string())?;
    let event = HookEvent::parse(ev_s).ok_or_else(|| format!("unsupported event '{ev_s}'"))?;
    let matcher = match obj.get("matcher").filter(|m| !m.is_null()) {
        Some(m) => Some(build_matcher(
            m.as_str()
                .ok_or_else(|| "'matcher' must be a string".to_string())?,
        )?),
        None => None,
    };
    let when_v = obj
        .get("when")
        .or_else(|| obj.get("condition"))
        .ok_or_else(|| "rule 'when' condition missing".to_string())?;
    let mut nodes = 0usize;
    let when = parse_condition(when_v, 1, &mut nodes)?;
    let then_v = obj
        .get("then")
        .or_else(|| obj.get("actions"))
        .ok_or_else(|| "rule 'then' actions missing".to_string())?;
    let arr = then_v
        .as_array()
        .ok_or_else(|| "'then' must be an array".to_string())?;
    if arr.is_empty() || arr.len() > MAX_ACTIONS_PER_RULE {
        return Err(format!("actions count must be 1..={MAX_ACTIONS_PER_RULE}"));
    }
    let mut then = Vec::with_capacity(arr.len());
    for a in arr {
        then.push(parse_action(a)?);
    }
    let on_failure = match obj
        .get("onFailure")
        .and_then(Value::as_str)
        .unwrap_or("continue")
    {
        "continue" => HookFailurePolicy::Continue,
        "block" => HookFailurePolicy::Block,
        other => {
            return Err(format!(
                "onFailure must be 'continue' or 'block', got '{other}'"
            ))
        }
    };
    let enabled_in_file = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    Ok(CompiledRule {
        id,
        event,
        matcher,
        enabled_in_file,
        when,
        then,
        on_failure,
    })
}

pub fn parse_rules_json(raw: &str) -> (Vec<CompiledRule>, Vec<String>) {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => parse_rules_values(&extract_rule_array(&v)),
        Err(e) => (
            Vec::new(),
            vec![format!("declarative hooks file invalid JSON: {e}")],
        ),
    }
}

fn extract_rule_array(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => {
            for key in ["hooks", "rules"] {
                if let Some(arr) = o.get(key).and_then(Value::as_array) {
                    return arr.clone();
                }
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

pub fn parse_rules_values(values: &[Value]) -> (Vec<CompiledRule>, Vec<String>) {
    let mut rules = Vec::new();
    let mut warnings = Vec::new();
    let capped = values.len().min(MAX_RULES_PER_PLUGIN);
    if values.len() > MAX_RULES_PER_PLUGIN {
        warnings.push(format!(
            "declarative hook rule budget limit {MAX_RULES_PER_PLUGIN} exceeded: {} extra rules skipped",
            values.len() - capped
        ));
    }
    for (idx, v) in values.iter().take(capped).enumerate() {
        match parse_one_rule(v, idx) {
            Ok(r) => rules.push(r),
            Err(e) => warnings.push(format!("rule #{idx} skipped: {e}")),
        }
    }
    (rules, warnings)
}

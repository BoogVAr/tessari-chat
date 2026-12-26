//! Condition AST parser and validation helpers for generic hook rules.

use regex::{Regex, RegexBuilder};
use serde_json::Value;

use super::model::{
    Condition, MatchOp, TextField, MAX_COND_DEPTH, MAX_COND_NODES, MAX_PATTERN_LEN,
};

pub(super) fn check_keys(
    obj: &serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<(), String> {
    for k in obj.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(format!("unknown key '{k}' (allowed: {allowed:?})"));
        }
    }
    Ok(())
}

pub(super) fn req_str<'a>(
    obj: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a str, String> {
    obj.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("required string '{key}' missing"))
}

fn is_secret_env_name(name: &str) -> bool {
    let u = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"]
        .iter()
        .any(|needle| u.contains(needle))
}

pub(super) fn valid_flag_name(flag: &str) -> bool {
    !flag.is_empty()
        && flag.chars().count() <= 64
        && flag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

fn static_file_path_ok(path: &str) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("file path must not be empty".to_string());
    }
    if super::file_check::path_is_sensitive(path) {
        return Err(format!("secret-sensitive path refused: {path}"));
    }
    if path.contains("..") {
        return Err(format!("parent traversal '..' refused in path: {path}"));
    }
    Ok(())
}

pub(super) fn build_regex(pattern: &str, case_insensitive: bool) -> Result<Regex, String> {
    if pattern.chars().count() > MAX_PATTERN_LEN {
        return Err(format!("pattern exceeds {MAX_PATTERN_LEN} chars budget"));
    }
    RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .size_limit(1 << 20)
        .build()
        .map_err(|e| format!("invalid regex: {e}"))
}

pub(super) fn parse_condition(
    v: &Value,
    depth: usize,
    nodes: &mut usize,
) -> Result<Condition, String> {
    if depth > MAX_COND_DEPTH {
        return Err(format!(
            "condition depth {depth} exceeds budget {MAX_COND_DEPTH}"
        ));
    }
    *nodes = nodes.saturating_add(1);
    if *nodes > MAX_COND_NODES {
        return Err(format!("condition nodes exceed budget {MAX_COND_NODES}"));
    }
    let obj = v
        .as_object()
        .ok_or_else(|| "condition must be an object".to_string())?;
    let combinators = ["type", "all", "any", "not"]
        .iter()
        .filter(|k| obj.contains_key(**k))
        .count();
    if combinators != 1 {
        return Err("condition must have exactly one of 'type', 'all', 'any', 'not'".to_string());
    }
    if let Some(all) = obj.get("all") {
        check_keys(obj, &["all"])?;
        let arr = all
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| "'all' must be a non-empty array".to_string())?;
        let mut out = Vec::with_capacity(arr.len());
        for c in arr {
            out.push(parse_condition(c, depth + 1, nodes)?);
        }
        return Ok(Condition::All(out));
    }
    if let Some(any) = obj.get("any") {
        check_keys(obj, &["any"])?;
        let arr = any
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| "'any' must be a non-empty array".to_string())?;
        let mut out = Vec::with_capacity(arr.len());
        for c in arr {
            out.push(parse_condition(c, depth + 1, nodes)?);
        }
        return Ok(Condition::Any(out));
    }
    if let Some(not) = obj.get("not") {
        check_keys(obj, &["not"])?;
        return Ok(Condition::Not(Box::new(parse_condition(
            not,
            depth + 1,
            nodes,
        )?)));
    }

    let kind = req_str(obj, "type")?;
    match kind {
        "text_matches" => {
            check_keys(
                obj,
                &[
                    "type",
                    "field",
                    "pattern",
                    "mode",
                    "op",
                    "ignore_case",
                    "min_chars",
                ],
            )?;
            let field = match req_str(obj, "field")? {
                "prompt" => TextField::Prompt,
                "tool_input" => TextField::ToolInput,
                "tool_output" => TextField::ToolOutput,
                "context" => TextField::Context,
                "cwd" => TextField::Cwd,
                "file_path" => TextField::FilePath,
                "command" => TextField::Command,
                "last_assistant_message" => TextField::LastAssistantMessage,
                f => return Err(format!("unknown text field '{f}'")),
            };
            let mode_s = obj
                .get("mode")
                .or_else(|| obj.get("op"))
                .and_then(Value::as_str)
                .unwrap_or("contains");
            let op = match mode_s {
                "contains" => MatchOp::Contains,
                "equals" => MatchOp::Equals,
                "prefix" => MatchOp::Prefix,
                "suffix" => MatchOp::Suffix,
                "regex" => MatchOp::Regex,
                "wildcard" => MatchOp::Wildcard,
                m => return Err(format!("unknown text match mode '{m}'")),
            };
            let pattern = req_str(obj, "pattern")?.to_string();
            if pattern.chars().count() > MAX_PATTERN_LEN {
                return Err(format!("pattern exceeds {MAX_PATTERN_LEN} chars"));
            }
            let ignore_case = obj
                .get("ignore_case")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let regex = if op == MatchOp::Regex {
                Some(build_regex(&pattern, ignore_case)?)
            } else {
                None
            };
            let min_chars = obj
                .get("min_chars")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok());
            Ok(Condition::TextMatches {
                field,
                op,
                pattern,
                regex,
                ignore_case,
                min_chars,
            })
        }
        "tool_is" => {
            check_keys(obj, &["type", "names"])?;
            let names: Vec<String> = obj
                .get("names")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if names.is_empty() || names.len() > 64 {
                return Err("'names' must be a non-empty array up to 64 entries".to_string());
            }
            Ok(Condition::ToolIs { names })
        }
        "skill_loaded" => {
            check_keys(obj, &["type", "name"])?;
            Ok(Condition::SkillLoaded {
                name: req_str(obj, "name")?.to_string(),
            })
        }
        "skill_ref_loaded" => {
            check_keys(obj, &["type", "skill", "ref"])?;
            Ok(Condition::SkillRefLoaded {
                skill: req_str(obj, "skill")?.to_string(),
                ref_name: req_str(obj, "ref")?.to_string(),
            })
        }
        "file_exists" => {
            check_keys(obj, &["type", "path"])?;
            let path = req_str(obj, "path")?.to_string();
            static_file_path_ok(&path)?;
            Ok(Condition::FileExists { path })
        }
        "file_contains" => {
            check_keys(obj, &["type", "path", "pattern", "ignore_case", "regex"])?;
            let path = req_str(obj, "path")?.to_string();
            static_file_path_ok(&path)?;
            let pattern = req_str(obj, "pattern")?.to_string();
            if pattern.chars().count() > MAX_PATTERN_LEN {
                return Err("file_contains pattern exceeds budget".to_string());
            }
            let ignore_case = obj
                .get("ignore_case")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_re = obj.get("regex").and_then(Value::as_bool).unwrap_or(false);
            let regex = if is_re {
                Some(build_regex(&pattern, ignore_case)?)
            } else {
                None
            };
            Ok(Condition::FileContains {
                path,
                pattern,
                ignore_case,
                regex,
            })
        }
        "env_is_set" => {
            check_keys(obj, &["type", "name"])?;
            let name = req_str(obj, "name")?.to_string();
            if is_secret_env_name(&name) {
                return Err(format!("secret env name refused: {name}"));
            }
            Ok(Condition::EnvIsSet { name })
        }
        "env_equals" => {
            check_keys(obj, &["type", "name", "value"])?;
            let name = req_str(obj, "name")?.to_string();
            if is_secret_env_name(&name) {
                return Err(format!("secret env name refused: {name}"));
            }
            Ok(Condition::EnvEquals {
                name,
                value: req_str(obj, "value")?.to_string(),
            })
        }
        "mode_is" => {
            check_keys(obj, &["type", "mode"])?;
            Ok(Condition::ModeIs {
                mode: req_str(obj, "mode")?.to_string(),
            })
        }
        "context_pct_gte" => {
            check_keys(obj, &["type", "percent"])?;
            let p = obj
                .get("percent")
                .and_then(Value::as_u64)
                .ok_or_else(|| "'percent' must be a non-negative integer".to_string())?;
            if p > 1000 {
                return Err("percent must be <= 1000".to_string());
            }
            Ok(Condition::ContextPctGte {
                percent: u32::try_from(p).map_err(|e| e.to_string())?,
            })
        }
        "flag_set" => {
            check_keys(obj, &["type", "flag"])?;
            let f = req_str(obj, "flag")?;
            if !valid_flag_name(f) {
                return Err(format!("invalid session flag name '{f}'"));
            }
            Ok(Condition::FlagSet {
                flag: f.to_string(),
            })
        }
        other => Err(format!("unknown condition type '{other}'")),
    }
}

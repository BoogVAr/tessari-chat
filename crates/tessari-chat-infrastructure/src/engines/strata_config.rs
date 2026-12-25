//! Pure derivation of Strata run-config copies via `user_args` group semantics.
//! Mirrors `strata_control/user_args.py` `groups`/`merge` rules (multi-value groups kept whole).

use std::path::Path;

use serde_json::Value;

use super::strata::{is_supported_kv_format, StrataDrafting, StrataOptions};

pub(super) fn valid_env_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn groups(args: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for a in args {
        if a.starts_with("--") || out.is_empty() {
            out.push(vec![a.clone()]);
        } else if let Some(last) = out.last_mut() {
            last.push(a.clone());
        }
    }
    out
}

fn flag_of(group: &[String]) -> &str {
    group
        .first()
        .map(String::as_str)
        .filter(|s| s.starts_with("--"))
        .unwrap_or("")
}

pub(super) fn merge_user_args(base_user: &[String], overrides: &[String]) -> Vec<String> {
    let ug = groups(overrides);
    let mine: Vec<String> = ug
        .iter()
        .map(|g| flag_of(g).to_string())
        .filter(|f| !f.is_empty())
        .collect();
    let mut merged: Vec<String> = Vec::new();
    for g in groups(base_user) {
        let flag = flag_of(&g);
        if flag.is_empty() || !mine.iter().any(|m| m == flag) {
            merged.extend(g);
        }
    }
    for g in ug {
        merged.extend(g);
    }
    merged
}

pub(super) fn is_qwen4_config(base: &Value) -> bool {
    let arch_qwen4 = base
        .get("arch")
        .and_then(Value::as_str)
        .is_some_and(|a| a.to_ascii_lowercase().contains("qwen4"));
    let has_mtp_key = base.get("qwen4_mtp").is_some();
    let exe_ref = base
        .get("exe")
        .and_then(Value::as_str)
        .unwrap_or("")
        .replace('\\', "/");
    let exe_name = exe_ref.rsplit('/').next().unwrap_or("");
    arch_qwen4
        || has_mtp_key
        || exe_ref == "component:strata-q4-lite"
        || exe_ref.starts_with("component:strata-q4-lite/")
        || exe_name.starts_with("strata-q4-lite")
}

fn arg_strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn find_flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

pub(super) fn base_context_tokens(base: &Value) -> Option<u64> {
    let args = arg_strings(base.get("args"));
    find_flag_value(&args, "--max-context")
        .or_else(|| find_flag_value(&args, "--ctx"))
        .and_then(|s| s.parse::<u64>().ok())
}

fn context_flag_for(base: &Value) -> &'static str {
    let args = arg_strings(base.get("args"));
    if args.iter().any(|a| a == "--max-context") {
        "--max-context"
    } else if args.iter().any(|a| a == "--ctx") {
        "--ctx"
    } else {
        "--max-context"
    }
}

fn push_flag_val(overrides: &mut Vec<String>, flag: &str, value: String) {
    overrides.push(flag.to_string());
    overrides.push(value);
}

pub(super) fn derive_run_config(
    base: &Value,
    opts: &StrataOptions,
    context_tokens: u64,
    log_path: &Path,
) -> tessari_chat_core::Result<Value> {
    if let Some(kv) = &opts.kv {
        if !is_supported_kv_format(kv) {
            return Err(tessari_chat_core::Error::Validation(
                "strata kv must be one of fp16, int8, q4_0, k8v4, auto",
            ));
        }
    }
    if let Some(n) = opts.kv_resident {
        if n != 0 && n < 20480 {
            return Err(tessari_chat_core::Error::Validation(
                "strata kv_resident must be 0 or >= 20480",
            ));
        }
    }
    if let Some(t) = opts.draft_tokens {
        if !(1..=7).contains(&t) {
            return Err(tessari_chat_core::Error::Validation(
                "strata draft tokens outside 1..=7",
            ));
        }
    }
    if opts.env.keys().any(|k| !valid_env_key(k)) {
        return Err(tessari_chat_core::Error::Validation(
            "strata env key must be non-empty [A-Z0-9_]+",
        ));
    }

    let mut out = base.clone();
    let obj = out
        .as_object_mut()
        .ok_or(tessari_chat_core::Error::Validation(
            "strata run config must be an object",
        ))?;
    obj.insert(
        "log".to_string(),
        Value::String(log_path.to_string_lossy().into_owned()),
    );
    if let Some(args_val) = base.get("args") {
        obj.insert("args_written".to_string(), args_val.clone());
    }

    let qwen4 = is_qwen4_config(base);
    let mut overrides = Vec::new();
    push_flag_val(
        &mut overrides,
        context_flag_for(base),
        context_tokens.max(1).to_string(),
    );
    if let Some(kv) = &opts.kv {
        push_flag_val(&mut overrides, "--kv", kv.clone());
    }

    if opts.disable_drafting {
        obj.insert("mtp".to_string(), Value::Bool(false));
        obj.insert("drafting".to_string(), Value::String("off".to_string()));
        if qwen4 {
            obj.insert(
                "qwen4_mtp_mode".to_string(),
                Value::String("off".to_string()),
            );
        }
    } else if let Some(tokens) = opts.draft_tokens {
        push_flag_val(&mut overrides, "--spec", tokens.to_string());
        let mode = match opts.drafting {
            StrataDrafting::Mtp => "mtp",
            StrataDrafting::Dflash2 => "dflash2",
        };
        obj.insert("drafting".to_string(), Value::String(mode.to_string()));
        if qwen4 {
            obj.insert("mtp".to_string(), Value::Bool(true));
            if opts.drafting == StrataDrafting::Mtp {
                obj.insert(
                    "qwen4_mtp_mode".to_string(),
                    Value::String("on".to_string()),
                );
            }
        }
    }

    if let Some(n) = opts.expert_cache {
        push_flag_val(&mut overrides, "--expert-cache", n.to_string());
    }
    if let Some(n) = opts.kv_resident {
        push_flag_val(&mut overrides, "--kv-resident", n.to_string());
    }
    if let Some(n) = opts.prompt_cache {
        push_flag_val(&mut overrides, "--prompt-cache", n.to_string());
    }
    if let Some(n) = opts.conversation_cache_mib {
        push_flag_val(&mut overrides, "--conversation-cache-mib", n.to_string());
    }

    let existing_ua = arg_strings(base.get("user_args"));
    let merged_ua = merge_user_args(&existing_ua, &overrides);
    obj.insert(
        "user_args".to_string(),
        Value::Array(merged_ua.into_iter().map(Value::String).collect()),
    );

    if !opts.env.is_empty() {
        let mut env_map = match base.get("env").and_then(Value::as_object) {
            Some(m) => m.clone(),
            None => serde_json::Map::new(),
        };
        for (k, v) in &opts.env {
            env_map.insert(k.clone(), Value::String(v.clone()));
        }
        obj.insert("env".to_string(), Value::Object(env_map));
    }

    Ok(out)
}

pub(super) fn has_non_default_overrides(
    opts: &StrataOptions,
    context_tokens: u64,
    base_context: Option<u64>,
) -> bool {
    *opts != StrataOptions::default() || base_context.map(|b| context_tokens != b).unwrap_or(false)
}

#[cfg(test)]
#[path = "strata_config_tests.rs"]
mod tests;

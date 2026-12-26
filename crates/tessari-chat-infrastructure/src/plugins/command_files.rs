//! Command markdown parsing, argument expansion, variable expansion and fingerprints.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// Splits YAML-like `---` frontmatter key:value lines and returns (fields, body).
pub(crate) fn frontmatter_fields_and_body(text: &str) -> (BTreeMap<String, String>, String) {
    let mut fields = BTreeMap::new();
    let mut body = text.to_string();
    let trimmed = text.trim_start_matches('\u{feff}');
    if let Some(rest) = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))
    {
        if let Some((block, tail)) = rest.split_once("\n---") {
            for line in block.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim().to_string();
                    let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                    if !key.is_empty() {
                        fields.insert(key, val);
                    }
                }
            }
            body = tail
                .strip_prefix("\r\n")
                .or_else(|| tail.strip_prefix('\n'))
                .unwrap_or(tail)
                .to_string();
        }
    }
    (fields, body)
}

fn tokenize_args(args: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = args.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            Some('"') => {
                if c == '"' {
                    quote = None;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else {
                    cur.push(c);
                }
            }
            _ => {
                if c.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                } else if c == '\'' || c == '"' {
                    quote = Some(c);
                    in_token = true;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                    in_token = true;
                } else {
                    cur.push(c);
                    in_token = true;
                }
            }
        }
    }
    if in_token {
        tokens.push(cur);
    }
    tokens
}

fn tail_starts_with(chars: &[char], prefix: &str) -> bool {
    let mut iter = chars.iter();
    prefix.chars().all(|p| iter.next() == Some(&p))
}

/// Renders a command template with single-pass `$` expansion (never re-scans replaced values).
/// Follows Claude argument substitution: `$0`/`$ARGUMENTS[0]` are 0-based, missing index stays
/// literal and does not count as receiving an argument, `$ARGUMENTS` takes full input, `\$` escapes.
pub fn render_command_body(
    template: &str,
    args: &str,
    plugin_root: &str,
    data_dir: &str,
) -> String {
    let expanded = expand_plugin_vars(template, plugin_root, data_dir);
    let chars: Vec<char> = expanded.chars().collect();
    let tokens = tokenize_args(args);
    let mut out = String::with_capacity(expanded.len() + args.len());
    let mut received_any = false;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' && chars.get(i + 1) == Some(&'$') {
            out.push('$');
            i += 2;
            continue;
        }
        if chars[i] != '$' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let slice = &chars[i..];
        if tail_starts_with(slice, "$ARGUMENTS[") {
            let mut close_rel = 11usize;
            while close_rel < slice.len() && slice[close_rel] != ']' {
                close_rel += 1;
            }
            if close_rel < slice.len() && close_rel > 11 {
                let digits: String = slice[11..close_rel].iter().collect();
                if digits.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(idx) = digits.parse::<usize>() {
                        if let Some(tok) = tokens.get(idx) {
                            out.push_str(tok);
                            received_any = true;
                        } else {
                            for ch in &slice[..close_rel + 1] {
                                out.push(*ch);
                            }
                        }
                        i += close_rel + 1;
                        continue;
                    }
                }
            }
        }
        if tail_starts_with(slice, "$ARGUMENTS") {
            out.push_str(args);
            received_any = true;
            i += 10;
            continue;
        }
        if slice.get(1).is_some_and(|c| c.is_ascii_digit()) {
            let mut end = 1usize;
            while end < slice.len() && slice[end].is_ascii_digit() {
                end += 1;
            }
            let digits: String = slice[1..end].iter().collect();
            if let Ok(idx) = digits.parse::<usize>() {
                if let Some(tok) = tokens.get(idx) {
                    out.push_str(tok);
                    received_any = true;
                    i += end;
                    continue;
                }
            }
            for ch in &slice[..end] {
                out.push(*ch);
            }
            i += end;
            continue;
        }
        out.push('$');
        i += 1;
    }
    if !received_any && !args.trim().is_empty() {
        out.push_str("\n\nARGUMENTS: ");
        out.push_str(args);
    }
    out
}

/// Substitutes `${CLAUDE_PLUGIN_ROOT}`, `${extensionPath}` and `${CLAUDE_PLUGIN_DATA}` in text.
pub fn expand_plugin_vars(text: &str, plugin_root: &str, data_dir: &str) -> String {
    text.replace("${CLAUDE_PLUGIN_ROOT}", plugin_root)
        .replace("${extensionPath}", plugin_root)
        .replace("${CLAUDE_PLUGIN_DATA}", data_dir)
}

/// Parses command markdown into (description, argument_hint, body_without_frontmatter).
pub(crate) fn parse_command_markdown(
    text: &str,
    fallback_name: &str,
) -> (String, Option<String>, String) {
    let (fields, body) = frontmatter_fields_and_body(text);
    let description = fields
        .get("description")
        .filter(|d| !d.trim().is_empty())
        .cloned()
        .or_else(|| {
            body.lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#'))
                .map(|l| l.chars().take(160).collect())
        })
        .unwrap_or_else(|| fallback_name.to_string());
    let argument_hint = fields
        .get("argument-hint")
        .or_else(|| fields.get("argumentHint"))
        .filter(|h| !h.is_empty())
        .cloned();
    (description, argument_hint, body)
}

/// Collects `.md` files under `base` sorted deterministically (contained in canonical base).
pub(crate) fn collect_md_files(base: &Path) -> Vec<PathBuf> {
    let Ok(real_base) = base.canonicalize() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    fn walk(dir: &Path, real_base: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let Ok(real) = p.canonicalize() else { continue };
            if !real.starts_with(real_base) {
                continue;
            }
            if real.is_dir() {
                walk(&real, real_base, out);
            } else if real.extension().and_then(|e| e.to_str()) == Some("md") {
                out.push(real);
            }
        }
    }
    walk(&real_base, &real_base, &mut out);
    out.sort();
    out
}

/// Relative command name for `file` under `base`: `sub/file.md` -> `sub:file`.
pub(crate) fn relative_command_name(base: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(base).unwrap_or(file);
    let mut parts: Vec<String> = rel
        .parent()
        .into_iter()
        .flat_map(|p| p.components())
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if let Some(stem) = file.file_stem() {
        parts.push(stem.to_string_lossy().into_owned());
    }
    parts.join(":")
}

#[derive(Serialize)]
struct FingerprintPayload<'a> {
    mcp: &'a BTreeMap<String, Value>,
    command_hooks: &'a Value,
}

/// Computes SHA-256 over canonical JSON of `{ mcp, command_hooks }` (sorted map keys).
pub fn capability_fingerprint(mcp: &BTreeMap<String, Value>, command_hooks: &Value) -> String {
    let canon_mcp: BTreeMap<String, Value> = mcp
        .iter()
        .map(|(k, v)| (k.clone(), canonical_value(v)))
        .collect();
    let canon_hooks = canonical_value(command_hooks);
    let payload = FingerprintPayload {
        mcp: &canon_mcp,
        command_hooks: &canon_hooks,
    };
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    let digest = Sha256::digest(&bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub(crate) fn canonical_value(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut sorted = Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                if let Some(sub) = map.get(k) {
                    sorted.insert(k.clone(), canonical_value(sub));
                }
            }
            Value::Object(sorted)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonical_value).collect()),
        other => other.clone(),
    }
}

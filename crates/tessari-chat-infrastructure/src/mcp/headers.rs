//! Pure `x-mcp-header` validation and `Mcp-Param-*` mirroring rules.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use serde_json::Value;

use super::encoding::encode_header_value;

const MAX_SAFE_JS_INT: i64 = 9_007_199_254_740_991;
const MAX_SAFE_JS_UINT: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy)]
enum ParamKind {
    Str,
    Int,
    Bool,
}

struct Binding {
    path: Vec<String>,
    header_name: String,
    kind: ParamKind,
}

fn is_tchar(c: char) -> bool {
    matches!(
        c,
        'A'..='Z'
            | 'a'..='z'
            | '0'..='9'
            | '!'
            | '#'
            | '$'
            | '%'
            | '&'
            | '\''
            | '*'
            | '+'
            | '-'
            | '.'
            | '^'
            | '_'
            | '`'
            | '|'
            | '~'
    )
}

fn collect_walk(
    node: &Value,
    via_property: bool,
    path: &mut Vec<String>,
    seen_headers: &mut BTreeSet<String>,
    out: &mut Vec<Binding>,
) -> Result<(), String> {
    match node {
        Value::Object(map) => {
            if let Some(xh) = map.get("x-mcp-header") {
                if !via_property {
                    return Err("x-mcp-header outside static properties path (items/composition/$ref forbidden)".to_string());
                }
                let name = xh
                    .as_str()
                    .ok_or_else(|| "x-mcp-header must be a string".to_string())?;
                if name.is_empty() || !name.chars().all(is_tchar) {
                    return Err(
                        "x-mcp-header must be a non-empty RFC 9110 HTTP field-name token"
                            .to_string(),
                    );
                }
                let lower = name.to_ascii_lowercase();
                if !seen_headers.insert(lower) {
                    return Err("x-mcp-header names must be case-insensitively unique".to_string());
                }
                let ty = map.get("type").and_then(Value::as_str).unwrap_or("");
                let kind = match ty {
                    "string" => ParamKind::Str,
                    "integer" => ParamKind::Int,
                    "boolean" => ParamKind::Bool,
                    _ => return Err(
                        "x-mcp-header only permitted on integer, string or boolean (not number)"
                            .to_string(),
                    ),
                };
                out.push(Binding {
                    path: path.clone(),
                    header_name: name.to_string(),
                    kind,
                });
            }

            if let Some(Value::Object(props)) = map.get("properties") {
                for (prop_key, sub) in props {
                    path.push(prop_key.clone());
                    let r = collect_walk(sub, true, path, seen_headers, out);
                    path.pop();
                    r?;
                }
            }
            for (k, v) in map {
                if k != "properties" {
                    collect_walk(v, false, path, seen_headers, out)?;
                }
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                collect_walk(item, false, path, seen_headers, out)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn collect_bindings(input_schema: &Value) -> Result<Vec<Binding>, String> {
    let mut bindings = Vec::new();
    let mut path = Vec::new();
    let mut seen = BTreeSet::new();
    // Root inputSchema itself is a schema object; properties under its root `properties`
    // key are top-level parameters (special-case root so root's own properties enter via `properties`).
    if let Some(map) = input_schema.as_object() {
        if let Some(xh) = map.get("x-mcp-header") {
            if xh.is_string() {
                return Err("x-mcp-header cannot annotate root schema object".to_string());
            }
        }
        if let Some(Value::Object(props)) = map.get("properties") {
            for (prop_key, sub) in props {
                path.push(prop_key.clone());
                let r = collect_walk(sub, true, &mut path, &mut seen, &mut bindings);
                path.pop();
                r?;
            }
        }
        for (k, v) in map {
            if k != "properties" {
                collect_walk(v, false, &mut path, &mut seen, &mut bindings)?;
            }
        }
    }
    Ok(bindings)
}

/// Validates `x-mcp-header` annotations for Streamable HTTP tool inclusion.
pub fn validate_x_mcp_headers(input_schema: &Value) -> Result<(), String> {
    collect_bindings(input_schema).map(|_| ())
}

/// Mirrors annotated arguments into `Mcp-Param-{Name}` headers (`null`/absent omitted).
pub fn mirror_x_mcp_headers(
    input_schema: &Value,
    arguments: &Value,
) -> Result<BTreeMap<String, String>, String> {
    let bindings = collect_bindings(input_schema)?;
    let mut headers = BTreeMap::new();
    for b in &bindings {
        let mut cur = arguments;
        let mut present = true;
        for seg in &b.path {
            match cur.get(seg.as_str()) {
                Some(next) => cur = next,
                None => {
                    present = false;
                    break;
                }
            }
        }
        if !present || cur.is_null() {
            continue;
        }
        let value_str = match (b.kind, cur) {
            (ParamKind::Str, Value::String(s)) => s.clone(),
            (ParamKind::Bool, Value::Bool(v)) => {
                if *v {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            (ParamKind::Int, Value::Number(n)) => {
                let in_range = n
                    .as_i64()
                    .map(|i| (-MAX_SAFE_JS_INT..=MAX_SAFE_JS_INT).contains(&i))
                    .unwrap_or(false)
                    || n.as_u64().map(|u| u <= MAX_SAFE_JS_UINT).unwrap_or(false);
                if !in_range {
                    return Err(format!(
                        "x-mcp-header integer value out of safe range for header {}",
                        b.header_name
                    ));
                }
                n.to_string()
            }
            _ => {
                return Err(format!(
                    "x-mcp-header argument type mismatch for header {}",
                    b.header_name
                ));
            }
        };
        headers.insert(
            format!("Mcp-Param-{}", b.header_name),
            encode_header_value(&value_str),
        );
    }
    Ok(headers)
}

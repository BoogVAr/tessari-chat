//! Inline tool-call markup fallback (XML `<function=...>` and JSON envelopes),
//! modeled on Strata's `parse_tool_call` + `toolformat` dialect rules.

use serde_json::{Map, Value};

/// Extracts inline `<tool_call>` blocks from model text. Returns the text with
/// tool blocks removed, parsed `(name, arguments_json)` calls, and the count of
/// unreadable/unclosed blocks that must trigger a model correction instead of
/// being executed or silently ignored. Only CLOSED `<tool_call>` blocks are ever
/// parsed; an unclosed tail is counted as unread and never yields a call.
pub fn extract_tool_calls(text: &str) -> (String, Vec<(String, String)>, usize) {
    let mut clean = String::with_capacity(text.len());
    let mut calls = Vec::new();
    let mut unread = 0usize;
    let mut rest = text;
    while let Some(start) = rest.find("<tool_call>") {
        clean.push_str(&rest[..start]);
        let after_open = start + "<tool_call>".len();
        let Some(rel_end) = rest[after_open..].find("</tool_call>") else {
            // Unclosed markup running to end of reply: never execute partially.
            unread += 1;
            return (clean.trim().to_string(), calls, unread);
        };
        let block_end = after_open + rel_end;
        let inner = &rest[after_open..block_end];
        match parse_block(inner) {
            Some((name, arguments)) => calls.push((name, arguments)),
            None => unread += 1,
        }
        rest = &rest[block_end + "</tool_call>".len()..];
    }
    clean.push_str(rest);
    (clean.trim().to_string(), calls, unread)
}

fn parse_block(inner: &str) -> Option<(String, String)> {
    if let Some((name, args)) = parse_json_envelope(inner) {
        return Some((name, args));
    }
    let fn_pos = inner.find("<function=")?;
    let after_lt = &inner[fn_pos + "<function=".len()..];
    let gt = after_lt.find('>')?;
    let name = after_lt[..gt].trim().to_string();
    if name.is_empty() {
        return None;
    }

    // Raw `<json>{...}</json>` payload wins when present and is a JSON object.
    if let Some(j_at) = inner.find("<json>") {
        if let Some(j_end_rel) = inner[j_at + "<json>".len()..].find("</json>") {
            let raw = &inner[j_at + "<json>".len()..j_at + "<json>".len() + j_end_rel];
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw.trim()) {
                return Some((
                    name,
                    serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string()),
                ));
            }
        }
    }

    let declared_types = parameter_types(&name);
    let mut args = Map::new();
    let mut cursor = &after_lt[gt + 1..];
    while let Some(at) = cursor.find("<parameter=") {
        let after_tag = &cursor[at + "<parameter=".len()..];
        let p_gt = after_tag.find('>')?;
        let key = after_tag[..p_gt].trim();
        if key.is_empty() {
            return None;
        }
        let value_and_rest = &after_tag[p_gt + 1..];
        // End of a parameter value: explicit </parameter> or (Strata #10203
        // recovery) the next <parameter=, </function> or end of block.
        let candidates = [
            value_and_rest.find("</parameter>"),
            value_and_rest.find("<parameter="),
            value_and_rest.find("</function>"),
        ];
        let mut stop_at = value_and_rest.len();
        let mut explicit_close = false;
        for found in candidates.into_iter().flatten() {
            if found < stop_at {
                stop_at = found;
            }
        }
        if value_and_rest[stop_at..].starts_with("</parameter>") {
            explicit_close = true;
        }
        let raw_value = &value_and_rest[..stop_at];
        let declared_type = declared_types
            .get(key)
            .and_then(|prop| prop.get("type"))
            .and_then(Value::as_str);
        let is_string_type = declared_type.map(|t| t == "string").unwrap_or(true);
        let value = if is_string_type {
            Value::String(strip_wrapper_newlines(raw_value).to_string())
        } else {
            coerce_value(raw_value, declared_type)
        };
        args.insert(key.to_string(), value);
        cursor = if explicit_close {
            &value_and_rest[stop_at + "</parameter>".len()..]
        } else {
            &value_and_rest[stop_at..]
        };
    }
    Some((
        name,
        serde_json::to_string(&Value::Object(args)).unwrap_or_else(|_| "{}".to_string()),
    ))
}

fn parse_json_envelope(inner: &str) -> Option<(String, String)> {
    let trimmed = inner.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let Value::Object(map) = serde_json::from_str::<Value>(trimmed).ok()? else {
        return None;
    };
    let fn_map = map
        .get("function")
        .and_then(Value::as_object)
        .unwrap_or(&map);
    let name = fn_map.get("name")?.as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    let arguments = match fn_map.get("arguments") {
        None | Some(Value::Null) => "{}".to_string(),
        Some(Value::Object(obj)) => serde_json::to_string(obj).unwrap_or_else(|_| "{}".to_string()),
        Some(Value::String(text)) => {
            if text.trim().is_empty() {
                "{}".to_string()
            } else {
                match serde_json::from_str::<Value>(text) {
                    Ok(Value::Object(obj)) => {
                        serde_json::to_string(&obj).unwrap_or_else(|_| "{}".to_string())
                    }
                    // Arguments that cannot become an object are unread, never guessed.
                    _ => return None,
                }
            }
        }
        Some(_) => return None,
    };
    Some((name.to_string(), arguments))
}

fn parameter_types(tool_name: &str) -> Map<String, Value> {
    for spec in super::tool_specs() {
        if spec.name == tool_name {
            if let Ok(Value::Object(schema)) = serde_json::from_str::<Value>(&spec.parameters_json)
            {
                if let Some(Value::Object(props)) = schema.get("properties") {
                    return props.clone();
                }
            }
            return Map::new();
        }
    }
    Map::new()
}

fn strip_wrapper_newlines(raw: &str) -> &str {
    let without_lead = raw
        .strip_prefix("\r\n")
        .or_else(|| raw.strip_prefix('\n'))
        .unwrap_or(raw);
    without_lead
        .strip_suffix("\r\n")
        .or_else(|| without_lead.strip_suffix('\n'))
        .unwrap_or(without_lead)
}

fn coerce_value(raw: &str, declared: Option<&str>) -> Value {
    let trimmed = raw.trim();
    match declared {
        Some("boolean") => match trimmed.to_ascii_lowercase().as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(trimmed.to_string()),
        },
        Some("integer") | Some("number") => parse_json_number(trimmed)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(trimmed.to_string())),
        Some("array") => match serde_json::from_str::<Value>(trimmed) {
            Ok(value @ Value::Array(_)) => value,
            _ => Value::String(trimmed.to_string()),
        },
        Some("object") => match serde_json::from_str::<Value>(trimmed) {
            Ok(value @ Value::Object(_)) => value,
            _ => Value::String(trimmed.to_string()),
        },
        _ => Value::String(strip_wrapper_newlines(raw).to_string()),
    }
}

fn parse_json_number(text: &str) -> Option<serde_json::Number> {
    if let Ok(n) = text.parse::<i64>() {
        return Some(n.into());
    }
    if let Ok(n) = text.parse::<u64>() {
        return Some(n.into());
    }
    let value: Value = serde_json::from_str(text).ok()?;
    value.as_f64().and_then(serde_json::Number::from_f64)
}

#[cfg(test)]
mod tests;

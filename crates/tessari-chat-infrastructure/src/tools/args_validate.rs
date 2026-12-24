//! Schema validation matching `dsh-tools` `validateJsonSchemaValue` messages and walk order.

use serde_json::Value;

pub fn validate_tool_args(
    schema: &Value,
    value: &Value,
    root_order: &[&str],
    item_order: Option<&[&str]>,
) -> Result<(), String> {
    let violations = check_node(schema, value, "", Some(root_order), item_order);
    if violations.is_empty() {
        Ok(())
    } else {
        Err(format!("invalid arguments: {}", violations.join("; ")))
    }
}

fn diagnostic_path(path: &str) -> &str {
    if path.is_empty() {
        "arguments"
    } else {
        path
    }
}

fn property_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn ordered_property_keys(props: &Value, order: Option<&[&str]>) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if let Some(preferred) = order {
        for k in preferred {
            if props.get(*k).is_some() {
                keys.push((*k).to_string());
            }
        }
    }
    if let Some(map) = props.as_object() {
        for k in map.keys() {
            if !keys.iter().any(|existing| existing == k) {
                keys.push(k.clone());
            }
        }
    }
    keys
}

fn check_node(
    schema: &Value,
    value: &Value,
    path: &str,
    cur_order: Option<&[&str]>,
    items_order: Option<&[&str]>,
) -> Vec<String> {
    let mut violations = Vec::new();
    if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
        let matches = branches
            .iter()
            .filter(|branch| check_node(branch, value, path, None, items_order).is_empty())
            .count();
        if matches != 1 {
            return vec![format!(
                "\"{}\" must match exactly one oneOf branch (matched {matches})",
                diagnostic_path(path)
            )];
        }
        return Vec::new();
    }
    let ty = schema.get("type").and_then(Value::as_str);
    match ty {
        Some("object") => {
            let Some(obj) = value.as_object() else {
                return vec![format!("\"{}\" must be an object", diagnostic_path(path))];
            };
            if let Some(req) = schema.get("required").and_then(Value::as_array) {
                for key in req.iter().filter_map(Value::as_str) {
                    if obj.get(key).is_none() {
                        violations.push(format!(
                            "missing required property \"{}\"",
                            property_path(path, key)
                        ));
                    }
                }
            }
            if let Some(props) = schema.get("properties") {
                for key in ordered_property_keys(props, cur_order) {
                    if let Some(child_value) = obj.get(&key) {
                        if let Some(child_schema) = props.get(&key) {
                            let child_path = property_path(path, &key);
                            violations.extend(check_node(
                                child_schema,
                                child_value,
                                &child_path,
                                None,
                                items_order,
                            ));
                        }
                    }
                }
            }
            if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                let props = schema.get("properties");
                for key in obj.keys() {
                    let declared = props.and_then(|p| p.get(key)).is_some();
                    if !declared {
                        violations.push(format!(
                            "\"{}\" is not a declared property (additionalProperties: false)",
                            property_path(path, key)
                        ));
                    }
                }
            }
        }
        Some("array") => {
            let Some(arr) = value.as_array() else {
                return vec![format!("\"{}\" must be an array", diagnostic_path(path))];
            };
            if let Some(items) = schema.get("items") {
                for (index, item) in arr.iter().enumerate() {
                    let item_path = format!("{path}[{index}]");
                    violations.extend(check_node(
                        items,
                        item,
                        &item_path,
                        items_order,
                        items_order,
                    ));
                }
            }
        }
        Some("string") => {
            if !value.is_string() {
                return vec![format!("\"{}\" must be a string", diagnostic_path(path))];
            }
        }
        Some("number") => {
            if !value.is_number() {
                return vec![format!("\"{}\" must be a number", diagnostic_path(path))];
            }
        }
        Some("integer") => {
            if !value
                .as_f64()
                .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
            {
                return vec![format!("\"{}\" must be an integer", diagnostic_path(path))];
            }
        }
        Some("boolean") => {
            if !value.is_boolean() {
                return vec![format!("\"{}\" must be a boolean", diagnostic_path(path))];
            }
        }
        Some("null") if !value.is_null() => {
            return vec![format!("\"{}\" must be null", diagnostic_path(path))];
        }
        _ => {}
    }

    if !violations.is_empty() {
        return violations;
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.iter().any(|entry| entry == value) {
            let allowed_json = serde_json::to_string(allowed).unwrap_or_else(|_| "[]".to_string());
            violations.push(format!(
                "\"{}\" must be one of {allowed_json}",
                diagnostic_path(path)
            ));
        }
    }
    violations
}

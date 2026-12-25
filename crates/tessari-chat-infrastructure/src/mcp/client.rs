//! Shared MCP client domain types and tool result shaping (stdio + HTTP).

use serde_json::Value;

use super::error::{McpError, McpResult};

/// Maximum formatted MCP tool text in characters returned to the model.
pub const MAX_TOOL_RESULT_CHARS: usize = 32_000;

/// One MCP tool discovered from `tools/list`.
#[derive(Debug, Clone)]
pub struct McpToolInfo {
    /// Tool name as reported by server (unmodified).
    pub name: String,
    /// Optional tool description (empty when absent).
    pub description: String,
    /// Server `inputSchema` JSON object passed through verbatim.
    pub input_schema: Value,
}

/// Formatted `CallToolResult` outcome (tool-level `isError` is not transport failure).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolCallOutcome {
    /// Concatenated text blocks and non-text placeholders, bounded and sanitized.
    pub text: String,
    /// Value of `CallToolResult.isError` (default false).
    pub is_error: bool,
}

/// Removes ASCII/Unicode control characters except newline and tab.
pub fn sanitize_tool_text(input: &str) -> String {
    input
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect()
}

/// Shapes `tools/call` result: fails closed on MRTR `InputRequiredResult`, formats
/// `CallToolResult` text content + placeholders, caps length and strips control chars.
pub fn shape_tool_call_result(result: &Value) -> McpResult<McpToolCallOutcome> {
    let result_type = result.get("resultType").and_then(Value::as_str);
    let has_content = result.get("content").and_then(Value::as_array).is_some();
    let has_input_requests =
        result.get("inputRequests").is_some() || result.get("requestState").is_some();
    if result_type == Some("input_required") || (has_input_requests && !has_content) {
        return Err(McpError::UnsupportedInteraction);
    }

    let content = result
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| McpError::Protocol {
            reason: "tools/call result is missing a content array".to_string(),
        })?;
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut parts = Vec::with_capacity(content.len());
    for block in content {
        let btype = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if btype == "text" {
            if let Some(t) = block.get("text").and_then(Value::as_str) {
                parts.push(t.to_string());
            }
        } else {
            parts.push(format!("[non-text MCP content block: {btype}]"));
        }
    }
    let sanitized = sanitize_tool_text(&parts.join("\n"));
    let char_count = sanitized.chars().count();
    let text = if char_count > MAX_TOOL_RESULT_CHARS {
        let cut: String = sanitized.chars().take(MAX_TOOL_RESULT_CHARS).collect();
        format!("{cut}\n... [truncated to {MAX_TOOL_RESULT_CHARS} characters]")
    } else {
        sanitized
    };
    Ok(McpToolCallOutcome { text, is_error })
}

/// Parses one page of `tools/list` result into typed tool infos + optional `nextCursor`.
pub fn parse_tools_page(result: &Value) -> McpResult<(Vec<McpToolInfo>, Option<String>)> {
    let arr = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| McpError::Protocol {
            reason: "tools/list result is missing tools array".to_string(),
        })?;
    let mut tools = Vec::with_capacity(arr.len());
    for t in arr {
        let name = t
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| McpError::Protocol {
                reason: "tools/list entry is missing non-empty name".to_string(),
            })?;
        let schema = t
            .get("inputSchema")
            .filter(|v| v.is_object())
            .cloned()
            .ok_or_else(|| McpError::Protocol {
                reason: "tools/list entry inputSchema must be a JSON object".to_string(),
            })?;
        let description = t
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        tools.push(McpToolInfo {
            name: name.to_string(),
            description,
            input_schema: schema,
        });
    }
    let next = result
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((tools, next))
}

/// Redacts non-trivial secret strings (>=4 chars) from diagnostic text with `[redacted]`.
pub fn redact_secret_text(text: &str, secrets: &[String]) -> String {
    super::stdio_io::redact_secrets(text, secrets)
}

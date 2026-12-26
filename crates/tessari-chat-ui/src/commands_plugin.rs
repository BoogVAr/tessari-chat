//! Slash-command parser supporting namespaced plugin commands alongside skills.

use crate::commands::{ComposerCommand, McpSlashAction, BUILTIN_COMMANDS};

const MAX_KNOWN_SHOWN: usize = 30;
const MAX_KNOWN_ITEM_CHARS: usize = 40;

/// Parses a trimmed draft against built-ins, `skill_names` and `plugin_command_names`.
pub fn parse_with_plugin_commands(
    draft: &str,
    skill_names: &[String],
    plugin_command_names: &[String],
) -> Result<Option<ComposerCommand>, String> {
    let Some(word) = draft.split_whitespace().next() else {
        return Ok(None);
    };
    if !word.starts_with('/') {
        return Ok(None);
    }
    if word == "/compact" {
        return Ok(Some(ComposerCommand::Compact));
    }
    if word == "/mcp" {
        return parse_mcp_command(draft);
    }

    let lower = draft.to_lowercase();
    let mut candidates: Vec<(&String, bool)> = skill_names
        .iter()
        .map(|n| (n, false))
        .chain(plugin_command_names.iter().map(|n| (n, true)))
        .collect();
    candidates.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));

    for (name, is_plugin_cmd) in candidates {
        let prefix = format!("/{}", name.to_lowercase());
        let boundary = lower
            .strip_prefix(&prefix)
            .map(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
            .unwrap_or(false);
        if boundary {
            let args = draft[name.len() + 1..].trim().to_string();
            if is_plugin_cmd {
                return Ok(Some(ComposerCommand::PluginCommand {
                    name: name.clone(),
                    args,
                }));
            }
            return Ok(Some(ComposerCommand::Skill {
                name: name.clone(),
                args,
            }));
        }
    }

    let mut known: Vec<String> = BUILTIN_COMMANDS
        .iter()
        .map(|(name, _)| (*name).to_string())
        .collect();
    known.extend(skill_names.iter().cloned());
    known.extend(plugin_command_names.iter().cloned());
    let total = known.len();
    let shown: Vec<String> = known
        .into_iter()
        .take(MAX_KNOWN_SHOWN)
        .map(|k| k.chars().take(MAX_KNOWN_ITEM_CHARS).collect())
        .collect();
    let mut joined = shown.join(", ");
    if total > MAX_KNOWN_SHOWN {
        joined.push_str(&format!(", ... (+{} more)", total - MAX_KNOWN_SHOWN));
    }
    Err(format!("unknown command {word} \u{2014} known: {joined}"))
}

fn parse_mcp_command(draft: &str) -> Result<Option<ComposerCommand>, String> {
    let tokens: Vec<&str> = draft.split_whitespace().collect();
    let action = match tokens.as_slice() {
        [_] | [_, "list"] => McpSlashAction::List,
        [_, "status"] => McpSlashAction::Status,
        [_, "test"] => McpSlashAction::TestAll,
        [_, "test", name]
            if !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') =>
        {
            McpSlashAction::TestOne((*name).to_string())
        }
        _ => {
            return Err(crate::mcp_state::MCP_USAGE_TEXT.to_string());
        }
    };
    Ok(Some(ComposerCommand::Mcp(action)))
}

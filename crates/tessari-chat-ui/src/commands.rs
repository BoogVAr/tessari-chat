//! Composer slash-commands: the scaffolding for typed commands in the chat
//! input. Parsing happens before a draft is sent; anything not starting
//! with `/` is a normal message. Besides the built-in commands, EVERY
//! registered skill is a command: `/{skill_name} {args}` loads the skill's
//! instructions and sends `{args}` as the request (the pi/Claude-Code
//! practice the palette UI advertises).

/// A parsed composer command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerCommand {
    /// `/compact` — compact the current chat's history now (the W-X5
    /// CompactHistory policy applied on demand, ignoring the threshold).
    Compact,
    /// `/{skill} {args}` — load the skill's SKILL.md into the context and
    /// send `args` as the user request (empty args = load only).
    Skill {
        /// Canonical skill name from the registry.
        name: String,
        /// Text after the command word.
        args: String,
    },
}

/// Built-in command rows for the palette (skills are added by the caller).
pub const BUILTIN_COMMANDS: &[(&str, &str)] = &[("/compact", "Compact the chat history now")];

/// Parses a trimmed draft against the registered `skill_names`. Returns
/// `Ok(None)` for normal message text, `Ok(Some(command))` for a known
/// command or skill, `Err` for an unknown `/…` word (naming the options).
pub fn parse(draft: &str, skill_names: &[String]) -> Result<Option<ComposerCommand>, String> {
    let Some(word) = draft.split_whitespace().next() else {
        return Ok(None);
    };
    if !word.starts_with('/') {
        return Ok(None);
    }
    if word == "/compact" {
        return Ok(Some(ComposerCommand::Compact));
    }
    // Skill names may contain spaces ("SQL Pro"), so match against the
    // draft's leading slash-path as a whole, longest name first, and only
    // on a word boundary.
    let lower = draft.to_lowercase();
    let mut names: Vec<&String> = skill_names.iter().collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let mut matched: Option<&String> = None;
    for name in names {
        let prefix = format!("/{}", name.to_lowercase());
        let boundary = lower
            .strip_prefix(&prefix)
            .map(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
            .unwrap_or(false);
        if boundary {
            matched = Some(name);
            break;
        }
    }
    if let Some(skill) = matched {
        let args = draft[skill.len() + 1..].trim().to_string();
        return Ok(Some(ComposerCommand::Skill {
            name: skill.clone(),
            args,
        }));
    }
    let mut known: Vec<&str> = BUILTIN_COMMANDS.iter().map(|(name, _)| *name).collect();
    known.extend(skill_names.iter().map(|name| name.as_str()));
    Err(format!(
        "unknown command {word} — known: {}",
        known.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skills() -> Vec<String> {
        vec!["rust-dev".to_string(), "SQL Pro".to_string()]
    }

    #[test]
    fn plain_text_is_not_a_command() {
        assert_eq!(parse("hello world", &skills()), Ok(None));
        assert_eq!(parse("", &skills()), Ok(None));
    }

    #[test]
    fn compact_parses() {
        assert_eq!(
            parse("/compact", &skills()),
            Ok(Some(ComposerCommand::Compact))
        );
    }

    #[test]
    fn skill_command_parses_with_and_without_args() {
        assert_eq!(
            parse("/rust-dev", &skills()),
            Ok(Some(ComposerCommand::Skill {
                name: "rust-dev".to_string(),
                args: String::new()
            }))
        );
        assert_eq!(
            parse("/rust-dev check this crate", &skills()),
            Ok(Some(ComposerCommand::Skill {
                name: "rust-dev".to_string(),
                args: "check this crate".to_string()
            }))
        );
        // Case-insensitive lookup resolves to the canonical registry name.
        assert_eq!(
            parse("/SQL Pro extract", &skills()),
            Ok(Some(ComposerCommand::Skill {
                name: "SQL Pro".to_string(),
                args: "extract".to_string()
            }))
        );
    }

    #[test]
    fn unknown_slash_word_errors() {
        let error = parse("/frobnicate now", &skills()).expect_err("unknown command");
        assert!(error.contains("/frobnicate"));
        assert!(error.contains("/compact"));
        assert!(error.contains("rust-dev"));
    }
}

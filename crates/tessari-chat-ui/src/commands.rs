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

/// Key handled by the open command palette before the textarea sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteKey {
    Up,
    Down,
    Tab,
    Enter,
    Escape,
}

/// Pure effect of a palette key on selection, draft and command execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    None,
    Move(usize),
    InsertText(String),
    RunCommand(String),
    Dismiss,
}

/// Whether the palette should be visible for the current draft.
pub fn palette_open_for_draft(draft: &str, dismissed: bool) -> bool {
    let trimmed = draft.trim_start();
    !dismissed && trimmed.starts_with('/') && !trimmed.chars().any(char::is_whitespace)
}

/// Pure keyboard reducer for the open palette (`commands` = visible row commands).
pub fn palette_key_action(commands: &[String], index: usize, key: PaletteKey) -> PaletteAction {
    if commands.is_empty() {
        return PaletteAction::None;
    }
    let len = commands.len();
    let current = index.min(len - 1);
    match key {
        PaletteKey::Up => PaletteAction::Move(if current == 0 { len - 1 } else { current - 1 }),
        PaletteKey::Down => PaletteAction::Move(if current + 1 >= len { 0 } else { current + 1 }),
        PaletteKey::Escape => PaletteAction::Dismiss,
        PaletteKey::Tab => PaletteAction::InsertText(format!("{} ", commands[current])),
        PaletteKey::Enter => PaletteAction::RunCommand(commands[current].clone()),
    }
}

/// 0-based character column at the end of single-line `text` (for `set_cursor_position`).
pub fn cursor_column_at_end(text: &str) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(u32::MAX)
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
    fn palette_open_condition_matches_single_slash_word() {
        assert!(palette_open_for_draft("/", false));
        assert!(palette_open_for_draft("/ru", false));
        assert!(palette_open_for_draft("  /ru", false));
        assert!(
            !palette_open_for_draft("/", true),
            "Escape dismisses palette"
        );
        assert!(!palette_open_for_draft("hello /ru", false));
        assert!(
            !palette_open_for_draft("/rust args", false),
            "space after command closes palette for extra args"
        );
        assert!(!palette_open_for_draft("", false));
    }

    #[test]
    fn palette_arrows_move_selection_and_wrap_not_chat() {
        let cmds = vec![
            "/compact".to_string(),
            "/rust".to_string(),
            "/sql".to_string(),
        ];
        assert_eq!(
            palette_key_action(&cmds, 0, PaletteKey::Down),
            PaletteAction::Move(1)
        );
        assert_eq!(
            palette_key_action(&cmds, 1, PaletteKey::Down),
            PaletteAction::Move(2)
        );
        assert_eq!(
            palette_key_action(&cmds, 2, PaletteKey::Down),
            PaletteAction::Move(0),
            "down wraps last -> first"
        );
        assert_eq!(
            palette_key_action(&cmds, 0, PaletteKey::Up),
            PaletteAction::Move(2),
            "up wraps first -> last"
        );
        assert_eq!(
            palette_key_action(&cmds, 2, PaletteKey::Up),
            PaletteAction::Move(1)
        );
        assert_eq!(
            palette_key_action(&[], 0, PaletteKey::Down),
            PaletteAction::None
        );
        assert_eq!(
            palette_key_action(&[], 0, PaletteKey::Up),
            PaletteAction::None
        );
    }

    #[test]
    fn palette_tab_inserts_command_with_trailing_space_for_extra_args() {
        let cmds = vec!["/compact".to_string(), "/SQL Pro".to_string()];
        let action = palette_key_action(&cmds, 1, PaletteKey::Tab);
        assert_eq!(action, PaletteAction::InsertText("/SQL Pro ".to_string()));
        let PaletteAction::InsertText(text) = action else {
            panic!("expected insert text");
        };
        assert!(
            !palette_open_for_draft(&text, false),
            "inserted trailing space closes menu so user can append text"
        );
        assert_eq!(
            cursor_column_at_end(&text),
            9,
            "cursor column is character count at end of '/SQL Pro '"
        );
        assert_eq!(cursor_column_at_end("/rust "), 6);
    }

    #[test]
    fn palette_enter_runs_selected_command_immediately() {
        let cmds = vec!["/compact".to_string(), "/rust-dev".to_string()];
        let action = palette_key_action(&cmds, 1, PaletteKey::Enter);
        assert_eq!(action, PaletteAction::RunCommand("/rust-dev".to_string()));
        let PaletteAction::RunCommand(cmd) = action else {
            panic!("expected run command");
        };
        let names = vec!["rust-dev".to_string()];
        assert_eq!(
            parse(&cmd, &names),
            Ok(Some(ComposerCommand::Skill {
                name: "rust-dev".to_string(),
                args: String::new()
            })),
            "Enter command parses to immediate skill-load command"
        );
        assert_eq!(
            palette_key_action(&cmds, 0, PaletteKey::Enter),
            PaletteAction::RunCommand("/compact".to_string())
        );
        assert_eq!(
            palette_key_action(&cmds, 0, PaletteKey::Escape),
            PaletteAction::Dismiss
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

//! Composer slash-commands: the scaffolding for typed commands in the chat
//! input. Parsing happens before a draft is sent; anything not starting
//! with `/` is a normal message. The set is deliberately small — the
//! registry grows as commands are designed.

/// A parsed composer command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerCommand {
    /// `/compact` — compact the current chat's history now (the W-X5
    /// CompactHistory policy applied on demand, ignoring the threshold).
    Compact,
}

/// Commands known to the registry (shown to the user; the parser accepts
/// exactly these, anything else is an error naming the input).
pub const KNOWN_COMMANDS: &[&str] = &["/compact"];

/// Parses a trimmed draft. Returns `Ok(None)` for normal message text,
/// `Ok(Some(command))` for a known command, `Err` for an unknown `/…` word.
pub fn parse(draft: &str) -> Result<Option<ComposerCommand>, String> {
    let Some(word) = draft.split_whitespace().next() else {
        return Ok(None);
    };
    if !word.starts_with('/') {
        return Ok(None);
    }
    match word {
        "/compact" => Ok(Some(ComposerCommand::Compact)),
        other => Err(format!(
            "unknown command {other} — known: {}",
            KNOWN_COMMANDS.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_not_a_command() {
        assert_eq!(parse("hello world"), Ok(None));
        assert_eq!(parse(""), Ok(None));
    }

    #[test]
    fn compact_parses() {
        assert_eq!(parse("/compact"), Ok(Some(ComposerCommand::Compact)));
    }

    #[test]
    fn unknown_slash_word_errors() {
        let error = parse("/frobnicate now").expect_err("unknown command");
        assert!(error.contains("/frobnicate"));
        assert!(error.contains("/compact"));
    }
}

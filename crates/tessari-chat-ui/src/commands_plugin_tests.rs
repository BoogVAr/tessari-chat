//! Unit tests for plugin slash-command parsing and palette key contract.

use crate::commands::{parse, ComposerCommand, PaletteAction, PaletteKey};
use crate::commands_plugin::parse_with_plugin_commands;

#[test]
fn pg3_commands_parse_plugin_command_longest_first_and_skill_coexist() {
    let skills = vec!["pack:deploy:guide".to_string(), "pack:skill".to_string()];
    let cmds = vec!["pack:dep".to_string(), "pack:deploy".to_string()];

    assert_eq!(
        parse_with_plugin_commands("/pack:deploy prod east", &skills, &cmds),
        Ok(Some(ComposerCommand::PluginCommand {
            name: "pack:deploy".to_string(),
            args: "prod east".to_string(),
        })),
        "plugin command with arguments must parse into PluginCommand"
    );
    assert_eq!(
        parse_with_plugin_commands("/PACK:DEP", &skills, &cmds),
        Ok(Some(ComposerCommand::PluginCommand {
            name: "pack:dep".to_string(),
            args: String::new(),
        })),
        "case-insensitive match resolves to canonical plugin command name"
    );
    assert_eq!(
        parse_with_plugin_commands("/pack:deploy:guide run", &skills, &cmds),
        Ok(Some(ComposerCommand::Skill {
            name: "pack:deploy:guide".to_string(),
            args: "run".to_string(),
        })),
        "skill sharing plugin prefix still resolves as skill"
    );
    assert!(
        parse("/pack:deploy prod", &[]).is_err(),
        "plain parse without plugin command list must not invent plugin execution"
    );
    assert_eq!(
        crate::commands::palette_key_action(&["/pack:deploy".to_string()], 0, PaletteKey::Tab),
        PaletteAction::InsertText("/pack:deploy ".to_string()),
        "Tab inserts command for argument editing instead of running it"
    );
}

#[test]
fn pg3_commands_unknown_plugin_command_error_is_bounded() {
    let cmds: Vec<String> = (0..100).map(|i| format!("plug{i}:cmd{i}")).collect();
    let err = match parse_with_plugin_commands("/plug99:missing", &[], &cmds) {
        Ok(_) => panic!("unknown command must return Err"),
        Err(e) => e,
    };
    assert!(
        err.contains("unknown command"),
        "refusal names unknown command: {err}"
    );
    assert!(
        err.chars().count() < 1500,
        "error known-list must be bounded (<1500 chars), got {} chars",
        err.chars().count()
    );
    assert!(
        err.contains("more"),
        "truncated known-list explains omitted commands: {err}"
    );
}

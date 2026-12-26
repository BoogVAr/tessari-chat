//! Unit tests for plugin manifest, layout, containment and command parsing.

use super::test_support::{write_file, write_manifest, TempDir};
use super::{parse_plugin_dir, resolve_plugin_rel, validate_plugin_name};
use serde_json::json;

#[test]
fn pg2p_manifest_optional_fallback_name_and_charset_rules() {
    let t = TempDir::new("name");
    let no_manifest = t.0.join("folder-plugin");
    std::fs::create_dir_all(no_manifest.join("skills")).unwrap_or_else(|e| panic!("mkdir: {e}"));
    let p =
        parse_plugin_dir(&no_manifest).unwrap_or_else(|e| panic!("no-manifest plugin loads: {e}"));
    assert!(!p.manifest_present);
    assert_eq!(p.name, "folder-plugin", "name falls back to folder name");
    assert!(
        p.default_enabled,
        "defaultEnabled defaults true when manifest absent"
    );

    write_manifest(
        &no_manifest,
        json!({"name": "my.plug-1", "defaultEnabled": false, "version": "2.1.0", "description": "Desc"}),
    );
    let p2 =
        parse_plugin_dir(&no_manifest).unwrap_or_else(|e| panic!("manifest plugin loads: {e}"));
    assert_eq!(p2.name, "my.plug-1");
    assert!(
        !p2.default_enabled,
        "explicit defaultEnabled false respected"
    );
    assert_eq!(p2.version, "2.1.0");
    assert_eq!(p2.description, "Desc");

    for bad in ["", "bad name", "a:b", "a@b", "-lead", "a/b", "a\\b"] {
        assert!(
            validate_plugin_name(bad).is_err(),
            "invalid plugin name {bad:?} refused"
        );
    }
    let long_name = "a".repeat(65);
    assert!(
        validate_plugin_name(&long_name).is_err(),
        "65-char name refused"
    );
    assert!(validate_plugin_name("Good-Name_1.2").is_ok());
    assert!(validate_plugin_name(&"a".repeat(64)).is_ok());

    write_manifest(&no_manifest, json!({"name": "bad:name"}));
    assert!(
        parse_plugin_dir(&no_manifest).is_err(),
        "invalid manifest name rejected"
    );
}

#[test]
fn pg2p_paths_must_be_dot_relative_and_contained_symlink_safe() {
    let t = TempDir::new("contain");
    let root = t.0.join("plug");
    let outside = t.0.join("outside-skills");
    write_file(
        &outside.join("evil/SKILL.md"),
        "---\nname: evil\ndescription: outside\n---\nsecret",
    );
    std::fs::create_dir_all(&root).unwrap_or_else(|e| panic!("mkdir: {e}"));

    assert!(
        resolve_plugin_rel(&root, "/abs/path", false).is_err(),
        "absolute path refused"
    );
    assert!(
        resolve_plugin_rel(&root, "../escape", false).is_err(),
        "dotdot path refused"
    );
    assert!(
        resolve_plugin_rel(&root, "skills", false).is_err(),
        "non ./ relative path refused"
    );
    assert!(
        resolve_plugin_rel(&root, ".", false).is_err(),
        "dot root refused unless allowed"
    );

    #[cfg(unix)]
    {
        let skills_dir = root.join("skills");
        std::fs::create_dir_all(&skills_dir).unwrap_or_else(|e| panic!("mkdir skills: {e}"));
        std::os::unix::fs::symlink(outside.join("evil"), skills_dir.join("linked-evil"))
            .unwrap_or_else(|e| panic!("symlink: {e}"));
        write_file(
            &skills_dir.join("good/SKILL.md"),
            "---\nname: good\ndescription: good skill\n---\nbody",
        );
        let p = parse_plugin_dir(&root).unwrap_or_else(|e| panic!("parse plugin: {e}"));
        assert_eq!(
            p.skills.len(),
            1,
            "symlinked skill outside plugin root excluded"
        );
        assert_eq!(p.skills[0].local_name, "good");
    }

    write_manifest(
        &root,
        json!({"name": "p", "skills": ["../outside-skills", "/abs", "skills"]}),
    );
    let p2 =
        parse_plugin_dir(&root).unwrap_or_else(|e| panic!("parse with bad manifest paths: {e}"));
    assert!(
        p2.skills.iter().all(|s| s.local_name != "evil"),
        "escaping manifest skills path not loaded"
    );
    assert!(
        p2.warnings.len() >= 3,
        "each invalid manifest skill path records a warning"
    );
}

#[test]
fn pg2p_skills_merge_adds_to_default_and_root_skill_layout() {
    let t = TempDir::new("skills");
    let dir = t.0.join("merge-plug");
    write_file(
        &dir.join("skills/a/SKILL.md"),
        "---\nname: a\ndescription: A skill\n---\nA body",
    );
    write_file(
        &dir.join("skills/b/SKILL.md"),
        "---\nname: b\ndescription: B skill\n---\nB body",
    );
    write_file(
        &dir.join("extra/c/SKILL.md"),
        "---\nname: c\ndescription: C skill\n---\nC body",
    );
    write_manifest(&dir, json!({"name": "mp", "skills": ["./extra"]}));
    let p = parse_plugin_dir(&dir).unwrap_or_else(|e| panic!("parse: {e}"));
    let names: Vec<&str> = p.skills.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names.len(),
        3,
        "manifest skills adds to default skills/: {names:?}"
    );
    assert!(names.contains(&"mp:a") && names.contains(&"mp:b") && names.contains(&"mp:c"));

    let single_dir = t.0.join("single");
    write_file(
        &single_dir.join("one/SKILL.md"),
        "---\nname: one\ndescription: One\n---\nOne body",
    );
    write_manifest(&single_dir, json!({"name": "sp", "skills": "./one"}));
    let p_single = parse_plugin_dir(&single_dir).unwrap_or_else(|e| panic!("parse single: {e}"));
    assert_eq!(
        p_single.skills.len(),
        1,
        "skills entry pointing at a single skill dir works"
    );
    assert_eq!(p_single.skills[0].name, "sp:one");

    let root_skill = t.0.join("rootskill");
    write_file(
        &root_skill.join("SKILL.md"),
        "---\nname: root-skill\ndescription: Root\n---\nBody",
    );
    let p_root = parse_plugin_dir(&root_skill).unwrap_or_else(|e| panic!("parse root skill: {e}"));
    assert_eq!(
        p_root.skills.len(),
        1,
        "root SKILL.md alone is a single skill when no skills/ folder"
    );
    assert_eq!(p_root.skills[0].name, "rootskill:root-skill");

    write_manifest(&root_skill, json!({"name": "rootskill", "skills": "."}));
    let p_dot = parse_plugin_dir(&root_skill).unwrap_or_else(|e| panic!("parse dot skill: {e}"));
    assert_eq!(
        p_dot.skills.len(),
        1,
        "skills [\".\"] loads root SKILL.md once without duplicate"
    );
}

#[test]
fn pg2p_commands_default_replace_and_nested_colon_names() {
    let t = TempDir::new("cmds");
    let dir = t.0.join("cmd-plug");
    write_file(
        &dir.join("commands/review.md"),
        "---\ndescription: Review code\nargument-hint: [file]\n---\nReview $ARGUMENTS",
    );
    write_file(
        &dir.join("commands/git/commit.md"),
        "---\ndescription: Commit changes\n---\nCommit!",
    );
    let p = parse_plugin_dir(&dir).unwrap_or_else(|e| panic!("parse default commands: {e}"));
    let names: Vec<&str> = p.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names.len(), 2, "two default commands found: {names:?}");
    assert!(names.contains(&"cmd-plug:review") && names.contains(&"cmd-plug:git:commit"));
    let review = p
        .commands
        .iter()
        .find(|c| c.local_name == "review")
        .unwrap_or_else(|| panic!("review cmd"));
    assert_eq!(review.argument_hint.as_deref(), Some("[file]"));
    assert_eq!(review.description, "Review code");
    assert!(
        !review.body.contains("description:"),
        "frontmatter stripped from command body"
    );

    write_file(
        &dir.join("alt/custom.md"),
        "---\ndescription: Custom only\n---\nCustom body",
    );
    write_manifest(
        &dir,
        json!({
            "name": "cmd-plug",
            "commands": {
                "alt/custom": {"source": "./alt/custom.md", "description": "Overridden desc"},
                "inline": {"content": "Inline $1 body", "description": "Inline desc", "argumentHint": "<x>"},
                "bad-both": {"source": "./alt/custom.md", "content": "x", "description": "both"},
                "bad-none": {"description": "none"}
            }
        }),
    );
    let p2 = parse_plugin_dir(&dir).unwrap_or_else(|e| panic!("parse manifest commands: {e}"));
    let names2: Vec<&str> = p2.commands.iter().map(|c| c.local_name.as_str()).collect();
    assert_eq!(
        names2.len(),
        2,
        "manifest commands map replaces default folder and skips invalid entries: {names2:?}"
    );
    assert!(names2.contains(&"alt/custom") && names2.contains(&"inline"));
    let inlined = p2
        .commands
        .iter()
        .find(|c| c.local_name == "inline")
        .unwrap_or_else(|| panic!("inline cmd"));
    assert_eq!(inlined.argument_hint.as_deref(), Some("<x>"));
    assert_eq!(inlined.body.trim(), "Inline $1 body");

    write_manifest(&dir, json!({"name": "cmd-plug", "commands": ["./alt"]}));
    let p3 = parse_plugin_dir(&dir).unwrap_or_else(|e| panic!("parse list commands: {e}"));
    assert_eq!(
        p3.commands.len(),
        1,
        "commands array replaces default commands/ dir"
    );
    assert_eq!(p3.commands[0].name, "cmd-plug:custom");
}

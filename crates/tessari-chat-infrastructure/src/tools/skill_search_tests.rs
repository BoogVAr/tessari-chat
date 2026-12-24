use super::*;

fn write_skill(
    root: &std::path::Path,
    dir_name: &str,
    name: &str,
    body: &str,
) -> std::path::PathBuf {
    let dir = root.join(dir_name);
    std::fs::create_dir_all(dir.join("references")).expect("mkdir skill");
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: desc of {name}\n---\n\n# {name}\n{body}\n"),
    )
    .expect("write SKILL.md");
    std::fs::write(
        dir.join("references/guide.md"),
        format!("GUIDE-BODY-{name}"),
    )
    .expect("write ref");
    dir
}

#[test]
fn discover_entries_uses_our_dirs_and_custom_folders_without_strata_dirs() {
    let base = std::env::temp_dir().join(format!("skill-disc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let sys_dir = base.join("system-skills");
    let inst_dir = base.join("skills");
    std::fs::create_dir_all(&sys_dir).expect("mkdir sys");
    std::fs::create_dir_all(&inst_dir).expect("mkdir inst");
    write_skill(&sys_dir, "a", "skill-alpha", "ALPHA-BODY");
    write_skill(&inst_dir, "b", "skill-beta", "BETA-BODY");
    let custom = write_skill(&base, "elsewhere-custom", "custom-gamma", "GAMMA-BODY");
    let _strata = write_skill(&base, "strata-live", "strata-only-skill", "STRATA-BODY");

    let found = discover_skill_entries(&[sys_dir, inst_dir], &[custom]);
    let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["skill-alpha", "skill-beta", "custom-gamma"],
        "{names:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn skill_tool_loads_by_name_itself_when_not_in_snapshot() {
    let base = std::env::temp_dir().join(format!("skill-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let sys_dir = base.join("system-skills");
    std::fs::create_dir_all(&sys_dir).expect("mkdir sys");
    let custom = write_skill(
        &base,
        "my-custom",
        "my-custom-skill",
        "UNIQUE-INSTRUCTIONS-XYZ",
    );
    let _strata = write_skill(&base, "strata-live", "strata-secret", "DO-NOT-LOAD");

    let out = execute_skill_tool_searching(
        "skill",
        r#"{"name":"my-custom-skill"}"#,
        &[],
        std::slice::from_ref(&sys_dir),
        std::slice::from_ref(&custom),
    )
    .expect("skill found by name without snapshot");
    assert!(out.contains("UNIQUE-INSTRUCTIONS-XYZ"), "{out}");
    assert!(out.contains("Base directory for this skill:"), "{out}");

    let ref_out = execute_skill_tool_searching(
        "read_skill_ref",
        r#"{"skill":"my-custom-skill","file":"references/guide.md"}"#,
        &[],
        std::slice::from_ref(&sys_dir),
        std::slice::from_ref(&custom),
    )
    .expect("ref found by skill name");
    assert!(ref_out.contains("GUIDE-BODY-my-custom-skill"), "{ref_out}");

    // Strata skills folder is never searched.
    let err = execute_skill_tool_searching(
        "skill",
        r#"{"name":"strata-secret"}"#,
        &[],
        &[sys_dir],
        std::slice::from_ref(&custom),
    )
    .expect_err("strata folder must not be searched");
    assert!(err.contains("unknown"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

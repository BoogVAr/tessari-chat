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
        &[],
        &[],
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
        &[],
        &[],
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
        &[],
        &[],
    )
    .expect_err("strata folder must not be searched");
    assert!(err.contains("unknown"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn skill_tool_excluding_blocks_disabled_skill_from_live_disk_search() {
    let base = std::env::temp_dir().join(format!("skill-excl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let sys_dir = base.join("system-skills");
    std::fs::create_dir_all(&sys_dir).expect("mkdir sys");
    let off_dir = write_skill(&sys_dir, "off-a", "off-skill", "OFF-SECRET-BODY-999");
    write_skill(&sys_dir, "on-a", "on-skill", "ON-BODY-777");

    let err = execute_skill_tool_searching(
        "skill",
        r#"{"name":"off-skill"}"#,
        &[],
        std::slice::from_ref(&sys_dir),
        &[],
        std::slice::from_ref(&off_dir),
        &["off-skill".to_string()],
    )
    .expect_err("disabled skill must not load even on live disk search");
    assert!(
        err.contains("unknown"),
        "refusal names unavailable skill: {err}"
    );
    assert!(
        !err.contains("OFF-SECRET-BODY-999"),
        "refusal never leaks skill body"
    );

    let ref_err = execute_skill_tool_searching(
        "read_skill_ref",
        r#"{"skill":"off-skill","file":"SKILL.md"}"#,
        &[],
        std::slice::from_ref(&sys_dir),
        &[],
        std::slice::from_ref(&off_dir),
        &["off-skill".to_string()],
    )
    .expect_err("disabled skill refs must not be readable");
    assert!(!ref_err.contains("OFF-SECRET-BODY-999"));

    let ok_out = execute_skill_tool_searching(
        "skill",
        r#"{"name":"on-skill"}"#,
        &[],
        std::slice::from_ref(&sys_dir),
        &[],
        std::slice::from_ref(&off_dir),
        &["off-skill".to_string()],
    )
    .expect("enabled skill still loads from search dir");
    assert!(ok_out.contains("ON-BODY-777"), "{ok_out}");
    assert!(!ok_out.contains("OFF-SECRET-BODY-999"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn skill_tool_excluding_folder_path_alone_blocks_load() {
    let base = std::env::temp_dir().join(format!("skill-excl-dir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let sys_dir = base.join("skills");
    std::fs::create_dir_all(&sys_dir).expect("mkdir skills");
    let off_dir = write_skill(&sys_dir, "off-b", "off-by-dir", "DIR_BLOCKED_BODY");
    write_skill(&sys_dir, "on-b", "on-by-dir", "DIR_ALLOWED_BODY");

    let err = execute_skill_tool_searching(
        "skill",
        r#"{"name":"off-by-dir"}"#,
        &[],
        std::slice::from_ref(&sys_dir),
        &[],
        std::slice::from_ref(&off_dir),
        &[],
    )
    .expect_err(
        "folder-only exclusion must block disabled skill folder even when names not listed",
    );
    assert!(
        !err.contains("DIR_BLOCKED_BODY"),
        "body never leaked: {err}"
    );

    let _ = std::fs::remove_dir_all(&base);
}

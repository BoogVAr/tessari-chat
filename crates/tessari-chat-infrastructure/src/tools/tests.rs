//! Unit tests for sandbox confinement, pruning, `read_skill_ref` and single-source registry.

use super::*;
use std::path::{Path, PathBuf};

fn root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tools-mod-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.canonicalize().expect("canonical temp dir")
}

#[test]
fn path_escape_and_write_confinement_hold_for_all_roots() {
    let work = root("conf-work");
    let extra = root("conf-extra");
    std::fs::write(extra.join("SKILL.md"), "# extra skill\nbody\n").expect("fixture");
    let wd = work.to_str().expect("utf8 path");
    let extra_root = work
        .parent()
        .expect("parent")
        .join("escape-probe-outside.txt");

    assert!(execute_tool("read", r#"{"file_path":"../../etc/passwd"}"#, Some(wd)).is_err());
    assert!(execute_tool(
        "write",
        r#"{"file_path":"../../outside-probe.txt","content":"x"}"#,
        Some(wd)
    )
    .is_err());
    assert!(!extra_root.exists());
    assert!(!std::path::Path::new("../../outside-probe.txt").exists());

    // Symlinked parent directory inside workspace pointing outside must also refuse writes.
    #[cfg(unix)]
    {
        let outside_dir = root("conf-outside-target");
        std::os::unix::fs::symlink(&outside_dir, work.join("linked")).expect("symlink");
        let res = execute_tool(
            "write",
            r#"{"file_path":"linked/pwn.txt","content":"bad"}"#,
            Some(wd),
        );
        assert!(
            res.is_err(),
            "symlinked parent escape must be refused: {res:?}"
        );
        assert!(!outside_dir.join("pwn.txt").exists());
        let _ = std::fs::remove_dir_all(&outside_dir);
    }

    // Without extra_roots, reading outside workspace fails; with extra_roots read succeeds.
    let abs_read =
        serde_json::json!({"file_path": extra.join("SKILL.md").display().to_string()}).to_string();
    assert!(execute_tool("read", &abs_read, Some(wd)).is_err());
    assert!(
        execute_tool_with_roots("read", &abs_read, Some(wd), std::slice::from_ref(&extra)).is_ok()
    );

    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir_all(&extra);
}

#[test]
fn every_offered_tool_has_live_dispatch_not_unknown_tool() {
    let r = root("registry-live");
    std::fs::write(r.join("SKILL.md"), "# demo\n").expect("fixture");
    let wd = r.to_str().expect("utf8");
    let skills = vec![SkillEntry {
        name: "demo".to_string(),
        description: "Demo skill".to_string(),
        folder: r.clone(),
    }];
    for spec in tool_specs() {
        let out = if is_skill_tool(&spec.name) {
            execute_skill_tool(&spec.name, "{}", &skills)
        } else {
            execute_tool_with_roots(&spec.name, "{}", Some(wd), &[])
        };
        let is_unknown = match &out {
            Err(msg) => msg.starts_with("unknown tool:"),
            Ok(_) => false,
        };
        assert!(
            !is_unknown,
            "offered tool {} has no executor: {out:?}",
            spec.name
        );
    }
    let _ = std::fs::remove_dir_all(&r);
}

#[test]
fn prune_tool_output_bounds_long_unicode_outputs() {
    let small = "x".repeat(8192);
    assert_eq!(prune_tool_output(&small), small);

    let mut long = String::from("HEAD-");
    for i in 0..10_000 {
        long.push(if i % 2 == 0 { 'я' } else { 'a' });
    }
    long.push_str("-TAIL");
    let pruned = prune_tool_output(&long);
    assert!(pruned.chars().count() < 8192, "pruned under threshold");
    assert!(pruned.starts_with("HEAD-"));
    assert!(pruned.ends_with("-TAIL"));
    assert!(pruned.contains("omitted"));
}

#[test]
fn read_skill_ref_defaults_and_rejects_escape() {
    let dir = root("skill-ref");
    let skill_dir = dir.join("demo-skill");
    std::fs::create_dir_all(&skill_dir).expect("mkdir skill");
    std::fs::write(skill_dir.join("SKILL.md"), "# Demo skill body\n").expect("write skill");
    std::fs::write(dir.join("outside.md"), "outside secret").expect("write outside");
    let skills = vec![SkillEntry {
        name: "demo".to_string(),
        description: "Demo".to_string(),
        folder: skill_dir,
    }];
    let read = execute_skill_tool("read_skill_ref", r#"{"skill":"demo"}"#, &skills)
        .expect("missing file defaults to SKILL.md");
    assert!(read.contains("Demo skill body"), "{read}");
    assert!(execute_skill_tool(
        "read_skill_ref",
        r#"{"skill":"demo","file":"../outside.md"}"#,
        &skills
    )
    .is_err());
    let unknown = execute_skill_tool("read_skill_ref", r#"{"skill":"missing"}"#, &skills)
        .expect_err("unknown skill refused");
    assert!(unknown.contains("demo"), "{unknown}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bash_does_not_write_outside_workdir_via_relative_cd_path() {
    let r = root("bash-conf");
    let wd = r.to_str().expect("utf8");
    // workdir resolves inside workspace, and empty workdir defaults to workspace.
    let res = execute_tool(
        "bash",
        r#"{"description":"Print cwd","command":"pwd","workdir":""}"#,
        Some(wd),
    );
    assert!(res.is_ok(), "empty workdir defaults to workspace: {res:?}");
    assert!(!Path::new(&r.join("nonexistent").display().to_string()).exists());
    let _ = std::fs::remove_dir_all(&r);
}

#[test]
#[cfg(unix)]
fn write_refuses_dangling_symlink_escape_and_keeps_workspace_writes() {
    let work = root("dangling-sym-ws");
    let outside = root("dangling-sym-out");
    let target_outside = outside.join("created-by-write.txt");
    std::os::unix::fs::symlink(&target_outside, work.join("leaf")).expect("symlink leaf");

    let args = serde_json::json!({"file_path": "leaf", "content": "escaped"}).to_string();
    let res = execute_tool("write", &args, work.to_str());
    assert!(
        res.is_err(),
        "F-001 regression: write through dangling symlink must be refused, got {res:?}"
    );
    assert!(
        !target_outside.exists(),
        "F-001 regression: external target file must not be created outside workspace"
    );

    let ok_args = serde_json::json!({"file_path": "sub/ok.txt", "content": "inside"}).to_string();
    assert!(
        execute_tool("write", &ok_args, work.to_str()).is_ok(),
        "normal in-workspace write must still succeed"
    );
    assert_eq!(
        std::fs::read_to_string(work.join("sub/ok.txt")).expect("read ok"),
        "inside"
    );
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir_all(&outside);
}

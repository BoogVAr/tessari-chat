//! `glob`/`grep`/`bash`/`skill` dsh behavior tests.

use super::*;
use std::path::{Path, PathBuf};

fn root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dsh-tools-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp root");
    dir.canonicalize().expect("canonical temp root")
}

fn write(root: &Path, rel: &str, content: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().expect("parent dir")).expect("mkdir parent");
    std::fs::write(p, content).expect("write fixture");
}

#[test]
fn glob_finds_patterns_hides_git_and_caps_results() {
    let r = root("glob");
    write(&r, "src/lib.rs", "fn lib() {}\n");
    write(&r, "src/nested/mod.rs", "fn nested() {}\n");
    write(&r, "docs/readme.md", "# hi\n");
    write(&r, ".git/config", "[core]\n");
    write(&r, "package.json", "{}\n");
    let wd = r.to_str().expect("test expectation");

    let rs_files =
        execute_tool("glob", r#"{"pattern":"src/**/*.rs"}"#, Some(wd)).expect("test expectation");
    assert!(rs_files.contains("src/lib.rs"), "{rs_files}");
    assert!(rs_files.contains("src/nested/mod.rs"), "{rs_files}");
    assert!(!rs_files.contains("readme.md"));

    // No-slash pattern matches basename at any depth (dsh glob semantics via rg).
    let md_any = execute_tool("glob", r#"{"pattern":"*.md"}"#, Some(wd)).expect("test expectation");
    assert!(
        md_any.contains("docs/readme.md") || md_any.contains("readme.md"),
        "{md_any}"
    );

    let git_check =
        execute_tool("glob", r#"{"pattern":"**/*"}"#, Some(wd)).expect("test expectation");
    assert!(
        !git_check.contains(".git/config"),
        ".git internals excluded: {git_check}"
    );
    assert!(git_check.contains("package.json"));

    let none = execute_tool("glob", r#"{"pattern":"*.nonexistent-ext"}"#, Some(wd))
        .expect("test expectation");
    assert_eq!(none, "No files found", "empty glob exact text: {none}");

    let blank = execute_tool("glob", r#"{"pattern":"  "}"#, Some(wd));
    assert!(blank.is_err(), "blank pattern refused");
    assert!(execute_tool("glob", r#"{"pattern":"*","path":"../"}"#, Some(wd)).is_err());

    for i in 0..105 {
        write(&r, &format!("many/f{i:03}.txt"), "x");
    }
    let capped =
        execute_tool("glob", r#"{"pattern":"many/*.txt"}"#, Some(wd)).expect("test expectation");
    assert!(
        capped.contains("Showing 100 of 105 paths."),
        "cap footer: {capped}"
    );
    let _ = std::fs::remove_dir_all(&r);
}

#[test]
fn grep_regex_include_and_grouped_format_and_refusals() {
    let r = root("grep");
    write(&r, "src/a.rs", "fn alpha() {}\nlet x = 1;\nfn beta() {}\n");
    write(&r, "src/b.rs", "fn alpha_two() {}\n");
    write(&r, "docs/note.md", "alpha docs\n");
    let wd = r.to_str().expect("test expectation");

    let hits = execute_tool(
        "grep",
        r#"{"pattern":"fn alpha","include":"*.rs"}"#,
        Some(wd),
    )
    .expect("grep ok");
    assert!(
        hits.contains("Found 2 matches"),
        "match header plural: {hits}"
    );
    assert!(
        hits.contains("Line 1: fn alpha() {}"),
        "grouped line format: {hits}"
    );
    assert!(
        hits.contains("src/a.rs") || hits.contains("a.rs"),
        "file group: {hits}"
    );
    assert!(
        !hits.contains("note.md"),
        "include filter respected: {hits}"
    );

    let one =
        execute_tool("grep", r#"{"pattern":"fn beta\\("}"#, Some(wd)).expect("test expectation");
    assert!(
        one.starts_with("Found 1 match\n"),
        "singular match noun: {one}"
    );

    let zero = execute_tool("grep", r#"{"pattern":"nonexistent_token_xyz"}"#, Some(wd))
        .expect("test expectation");
    assert_eq!(zero, "No matches found");

    assert!(
        execute_tool("grep", r#"{"pattern":"("}"#, Some(wd)).is_err(),
        "invalid regex refused"
    );
    let neg =
        execute_tool("grep", r#"{"pattern":"alpha","include":"!*.rs"}"#, Some(wd)).unwrap_err();
    assert!(
        neg.contains("include must be a positive glob filter"),
        "{neg}"
    );
    let comma = execute_tool(
        "grep",
        r#"{"pattern":"alpha","include":"*.rs,*.md"}"#,
        Some(wd),
    )
    .unwrap_err();
    assert!(comma.contains("include must be one glob"), "{comma}");
    assert!(execute_tool("grep", r#"{"pattern":""}"#, Some(wd)).is_err());
    let _ = std::fs::remove_dir_all(&r);
}

#[test]
fn bash_runs_in_workdir_with_markers_timeout_and_shell_alias() {
    let r = root("bash");
    write(&r, "sub/hello.txt", "inside\n");
    let wd = r.to_str().expect("test expectation");

    let out = execute_tool(
        "bash",
        r#"{"description":"Print file from subdirectory","command":"cat hello.txt"}"#,
        Some(wd),
    );
    // cwd defaults to workspace root — use workdir "sub".
    let out_sub = execute_tool(
        "bash",
        r#"{"description":"Print file from subdirectory","command":"cat hello.txt","workdir":"sub"}"#,
        Some(wd),
    )
    .expect("bash ok");
    assert!(out_sub.contains("inside"), "workdir honored: {out_sub}");
    assert!(out.is_ok(), "bash without workdir runs: {out:?}");

    let fail = execute_tool(
        "bash",
        r#"{"description":"Emit stderr and exit three","command":"echo oops >&2; exit 3"}"#,
        Some(wd),
    )
    .expect("test expectation");
    assert!(fail.contains("[stderr]") && fail.contains("oops"), "{fail}");
    assert!(
        fail.contains("[exit code: 3]"),
        "dsh exit code marker: {fail}"
    );
    assert!(
        is_tool_error_probe(&fail),
        "helper probe for non-zero marker: {fail}"
    );

    let silent = execute_tool(
        "bash",
        r#"{"description":"Run silent command","command":"exit 0"}"#,
        Some(wd),
    )
    .expect("test expectation");
    assert_eq!(silent, "(no output)", "dsh no-output text: {silent}");

    assert!(execute_tool(
        "bash",
        r#"{"description":"Empty","command":"  "}"#,
        Some(wd)
    )
    .is_err());
    assert!(execute_tool(
        "bash",
        r#"{"description":"Escape","command":"pwd","workdir":"../../"}"#,
        Some(wd)
    )
    .is_err());

    // Alias `shell` maps to `bash` handler.
    let via_shell = execute_tool(
        "shell",
        r#"{"description":"Echo through alias","command":"echo alias_ok"}"#,
        Some(wd),
    )
    .expect("shell exec alias works");
    assert!(via_shell.contains("alias_ok"));

    // Timeout test: python signal.pause() blocks forever until timeout kills the group.
    let timed = execute_tool(
        "bash",
        r#"{"description":"Sleep until timeout","command":"python3 -c 'import signal; signal.pause()'","timeoutMs":200}"#,
        Some(wd),
    )
    .expect("timeout returns rendered result, not hang");
    assert!(
        timed.contains("[still running after 200ms; moved to background job bash-"),
        "promoteOnTimeout moves command to background job instead of killing: {timed}"
    );
    if let Some(pos) = timed.find("bash-") {
        let hex: String = timed[pos + 5..].chars().take(16).collect();
        assert_eq!(hex.len(), 16, "16 hex job id suffix: {timed}");
        let id = format!("bash-{hex}");
        let killed = execute_tool("job_kill", &format!("{{\"job_id\":\"{id}\"}}"), Some(wd))
            .expect("cleanup job_kill must find the promoted job");
        assert_eq!(killed, format!("requested cancellation of job {id}"));
        let waited = execute_tool(
            "job_output",
            &format!("{{\"job_id\":\"{id}\",\"wait\":true,\"timeout_ms\":5000}}"),
            Some(wd),
        )
        .expect("cleanup job_output wait");
        assert!(
            waited.contains("[status: killed"),
            "promoted timeout job must be dead at test exit: {waited}"
        );
    }
    let _ = std::fs::remove_dir_all(&r);
}

fn is_tool_error_probe(output: &str) -> bool {
    output
        .lines()
        .rev()
        .any(|l| l.trim().starts_with("[exit code:") && l.trim() != "[exit code: 0]")
}

#[test]
fn skill_loads_full_skill_md_in_skill_content_and_refuses_unknown() {
    let dir = root("skill-load");
    let folder = dir.join("big-skill");
    std::fs::create_dir_all(folder.join("references")).expect("test expectation");
    let filler = "instruction line with clear guidance for the model\n".repeat(400); // ~17 KB
    std::fs::write(
        folder.join("SKILL.md"),
        format!("# Big skill\n{filler}\nEND-OF-SKILL-BODY\n"),
    )
    .expect("test expectation");
    std::fs::write(
        folder.join("references/r.md"),
        "ref line one\nref line two\n",
    )
    .expect("test expectation");
    let skills = vec![SkillEntry {
        name: "big-skill".to_string(),
        description: "A big skill".to_string(),
        folder: folder.clone(),
    }];

    assert!(is_skill_tool("skill"));
    assert!(is_skill_tool("read_skill_ref"));
    assert!(!is_skill_tool("list_skills"));

    let loaded =
        execute_skill_tool("skill", r#"{"name":"big-skill"}"#, &skills).expect("skill load");
    assert!(
        loaded.starts_with("<skill_content name=\"big-skill\">"),
        "{:.120}",
        loaded
    );
    assert!(loaded.contains("<skill_resources>"), "{loaded}");
    assert!(
        loaded.contains(&format!(
            "Base directory for this skill: {}",
            folder.display()
        )),
        "{loaded}"
    );
    assert!(loaded.contains("<skill_instructions>"), "{loaded}");
    assert!(
        loaded.contains("END-OF-SKILL-BODY"),
        "full SKILL.md body present (not cut at 8192)"
    );
    assert!(loaded.trim_end().ends_with("</skill_content>"));

    let unk = execute_skill_tool("skill", r#"{"name":"nope"}"#, &skills).unwrap_err();
    assert!(
        unk.contains("big-skill"),
        "unknown refusal lists available skills: {unk}"
    );

    // read_skill_ref keeps its exact contract for references and default SKILL.md.
    let ranged = execute_skill_tool(
        "read_skill_ref",
        r#"{"skill":"big-skill","file":"references/r.md","start_line":2,"end_line":2}"#,
        &skills,
    )
    .expect("test expectation");
    assert_eq!(ranged, "2: ref line two");
    let _ = std::fs::remove_dir_all(&dir);
}

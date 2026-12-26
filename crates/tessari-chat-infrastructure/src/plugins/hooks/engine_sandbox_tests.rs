//! Generic file sandbox, onFailure and empty-snapshot isolation tests.

use serde_json::json;

use super::test_ctx::CtxFixture;
use super::*;

#[test]
fn pg6_file_exists_and_contains_sandbox_and_root_prefix() {
    let fx = CtxFixture::new("files");
    std::fs::write(fx.cwd.join("note.txt"), "hello sandbox world")
        .unwrap_or_else(|e| panic!("w: {e}"));
    std::fs::write(fx.plugin_root.join("inside.txt"), "plugin marker")
        .unwrap_or_else(|e| panic!("w: {e}"));

    let ex = json!({"event":"PreToolUse","when":{"type":"file_exists","path":"note.txt"},"then":[{"type":"notify","text":"m"}]});
    let (r, w) = parse_rules_values(&[ex]);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(
        evaluate_declarative(
            &r,
            HookEvent::PreToolUse,
            "pack",
            &fx.context(HookEvent::PreToolUse, ""),
            &mut HookSessionState::default(),
            &|_| None
        )
        .notices
        .len(),
        1
    );

    let rooted = json!({"event":"PreToolUse","when":{"type":"file_exists","path":"${CLAUDE_PLUGIN_ROOT}/inside.txt"},"then":[{"type":"notify","text":"m"}]});
    let (r2, w2) = parse_rules_values(&[rooted]);
    assert!(w2.is_empty(), "{w2:?}");
    assert_eq!(
        evaluate_declarative(
            &r2,
            HookEvent::PreToolUse,
            "pack",
            &fx.context(HookEvent::PreToolUse, ""),
            &mut HookSessionState::default(),
            &|_| None
        )
        .notices
        .len(),
        1
    );

    let contains = json!({"event":"PreToolUse","when":{"type":"file_contains","path":"note.txt","pattern":"SANDBOX","ignore_case":true},"then":[{"type":"notify","text":"m"}]});
    let (r3, _) = parse_rules_values(&[contains]);
    assert_eq!(
        evaluate_declarative(
            &r3,
            HookEvent::PreToolUse,
            "pack",
            &fx.context(HookEvent::PreToolUse, ""),
            &mut HookSessionState::default(),
            &|_| None
        )
        .notices
        .len(),
        1
    );
}

#[test]
fn pg6_file_sandbox_allows_bgv_symlink_root_but_rejects_escape() {
    let fx = CtxFixture::new("bgvlink");
    let scope_dir = fx.root.join("real-bgv");
    std::fs::create_dir_all(scope_dir.join("plans")).unwrap_or_else(|e| panic!("mkdir: {e}"));
    std::fs::write(scope_dir.join("plans/ACTIVE_PLAN.md"), "plan")
        .unwrap_or_else(|e| panic!("w: {e}"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&scope_dir, fx.cwd.join(".bgv"))
        .unwrap_or_else(|e| panic!("symlink: {e}"));

    let r = json!({"event":"PreToolUse","when":{"type":"file_exists","path":".bgv/plans/ACTIVE_PLAN.md"},"then":[{"type":"notify","text":"m"}]});
    let (rules, w) = parse_rules_values(&[r]);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(
        evaluate_declarative(
            &rules,
            HookEvent::PreToolUse,
            "pack",
            &fx.context(HookEvent::PreToolUse, ""),
            &mut HookSessionState::default(),
            &|_| None
        )
        .notices
        .len(),
        1,
        ".bgv symlinked project scope dir readable"
    );

    assert!(
        super::file_check::resolve_sandbox_path("../outside.txt", &fx.cwd, &fx.plugin_root)
            .is_err()
    );
    assert!(
        super::file_check::resolve_sandbox_path(".ssh/id_rsa", &fx.cwd, &fx.plugin_root).is_err()
    );

    let outside = fx.root.join("outside_secret.txt");
    std::fs::write(&outside, "TOP_SECRET_VALUE").unwrap_or_else(|e| panic!("w: {e}"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, fx.cwd.join("link.txt"))
        .unwrap_or_else(|e| panic!("symlink: {e}"));
    assert!(
        super::file_check::resolve_sandbox_path("link.txt", &fx.cwd, &fx.plugin_root).is_err(),
        "symlink escaping cwd refused"
    );
    let leak = json!({"event":"PreToolUse","when":{"type":"file_contains","path":"link.txt","pattern":"TOP_SECRET_VALUE"},"then":[{"type":"deny","reason":"leaked"}]});
    let (lrules, _) = parse_rules_values(&[leak]);
    assert!(evaluate_declarative(
        &lrules,
        HookEvent::PreToolUse,
        "pack",
        &fx.context(HookEvent::PreToolUse, ""),
        &mut HookSessionState::default(),
        &|_| None
    )
    .deny_reason
    .is_none());
}

#[test]
fn pg6_file_contains_read_cap_256kib_and_regex_mode() {
    let fx = CtxFixture::new("readcap");
    let big = format!("START_UNIQUE_HEAD{}{MARKER}", "a".repeat(300 * 1024));
    std::fs::write(fx.cwd.join("big.txt"), big).unwrap_or_else(|e| panic!("w: {e}"));
    let head_rule = json!({"event":"PreToolUse","when":{"type":"file_contains","path":"big.txt","pattern":"START_UNIQUE_HEAD"},"then":[{"type":"notify","text":"m"}]});
    let (hr, _) = parse_rules_values(&[head_rule]);
    assert_eq!(
        evaluate_declarative(
            &hr,
            HookEvent::PreToolUse,
            "pack",
            &fx.context(HookEvent::PreToolUse, ""),
            &mut HookSessionState::default(),
            &|_| None
        )
        .notices
        .len(),
        1,
        "positive control at file start must match"
    );

    let tail_rule = json!({"event":"PreToolUse","when":{"type":"file_contains","path":"big.txt","pattern":MARKER},"then":[{"type":"notify","text":"m"}]});
    let (tr, _) = parse_rules_values(&[tail_rule]);
    assert_eq!(
        evaluate_declarative(
            &tr,
            HookEvent::PreToolUse,
            "pack",
            &fx.context(HookEvent::PreToolUse, ""),
            &mut HookSessionState::default(),
            &|_| None
        )
        .notices
        .len(),
        0,
        "bytes past 256KiB not read"
    );

    let re_rule = json!({"event":"PreToolUse","when":{"type":"file_contains","path":"big.txt","pattern":"START_[A-Z]+_HEAD","regex":true},"then":[{"type":"notify","text":"m"}]});
    let (rr, w) = parse_rules_values(&[re_rule]);
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(
        evaluate_declarative(
            &rr,
            HookEvent::PreToolUse,
            "pack",
            &fx.context(HookEvent::PreToolUse, ""),
            &mut HookSessionState::default(),
            &|_| None
        )
        .notices
        .len(),
        1
    );
}

const MARKER: &str = "END_OF_FILE_UNIQUE_MARKER";

#[test]
fn pg6_on_failure_continue_vs_block_policies() {
    let fx = CtxFixture::new("onfail");
    std::fs::create_dir_all(fx.cwd.join("adir")).unwrap_or_else(|e| panic!("mkdir: {e}"));
    for (ev, policy, expect_deny) in [
        (HookEvent::PreToolUse, "continue", false),
        (HookEvent::PreToolUse, "block", true),
        (HookEvent::PostToolUse, "block", false),
    ] {
        let r = json!({"id":"flaky","event":ev.as_str(),"onFailure":policy,"when":{"type":"file_contains","path":"adir","pattern":"x"},"then":[{"type":"notify","text":"never"}]});
        let (rules, w) = parse_rules_values(&[r]);
        assert!(w.is_empty(), "{w:?}");
        let out = evaluate_declarative(
            &rules,
            ev,
            "pack",
            &fx.context(ev, ""),
            &mut HookSessionState::default(),
            &|_| None,
        );
        assert_eq!(
            out.deny_reason.is_some(),
            expect_deny,
            "policy {policy} on {ev:?}"
        );
        assert!(out.audit.iter().any(|a| a.error.is_some()));
        assert!(out.notices.is_empty());
    }
}

#[test]
fn pg6_empty_rule_snapshot_produces_zero_effects() {
    let fx = CtxFixture::new("empty");
    let mut ctx = fx.context(HookEvent::PreToolUse, "anything");
    ctx.tool_input_json = r#"{"command":"sleep 5; rm -rf x"}"#;
    let mut st = HookSessionState::default();
    st.flags.insert("pre".to_string());
    let pos_rules = parse_rules_values(&[json!({"event":"PreToolUse","when":{"type":"flag_set","flag":"pre"},"then":[{"type":"deny","reason":"active"}]})]).0;
    let pos_out = evaluate_declarative(
        &pos_rules,
        HookEvent::PreToolUse,
        "pack",
        &ctx,
        &mut st.clone(),
        &|_| None,
    );
    assert_eq!(
        pos_out.deny_reason.as_deref(),
        Some("active"),
        "positive control: present rule fires on same context"
    );
    let out = evaluate_declarative(&[], HookEvent::PreToolUse, "pack", &ctx, &mut st, &|_| None);
    assert_eq!(
        out,
        HookOutcome::default(),
        "no active plugin rules -> completely empty outcome"
    );
    assert!(
        st.flags.contains("pre"),
        "session state untouched when snapshot empty"
    );
}

#[test]
fn pg6_file_exists_missing_parent_dir_returns_false_not_error() {
    use super::model::parse_rules_json;
    let fx = CtxFixture::new("missingparent");
    let raw = serde_json::json!([
        {"id":"neg-fe","event":"PreToolUse","when":{"not":{"type":"file_exists","path":"not_yet_dir/missing.txt"}},"then":[{"type":"deny","reason":"missing ok"}]},
        {"id":"pos-fe","event":"PreToolUse","when":{"type":"file_exists","path":"not_yet_dir/missing.txt"},"then":[{"type":"deny","reason":"exists"}]}
    ]).to_string();
    let (rules, warnings) = parse_rules_json(&raw);
    assert!(warnings.is_empty(), "rules compile: {warnings:?}");
    let ctx = fx.context(HookEvent::PreToolUse, "");
    let mut st = HookSessionState::default();
    let out = evaluate_declarative(
        &rules,
        HookEvent::PreToolUse,
        "pack",
        &ctx,
        &mut st,
        &|_| None,
    );
    assert!(
        out.audit.iter().all(|a| a.error.is_none()),
        "no condition errors for non-existing parent dirs: {:?}",
        out.audit
    );
    assert!(
        out.deny_reason
            .as_deref()
            .is_some_and(|d| d.contains("missing ok")),
        "not(file_exists) matched cleanly when parent dir absent"
    );

    let bad = r#"[{"id":"esc","event":"PreToolUse","when":{"type":"file_exists","path":"${CLAUDE_PLUGIN_ROOT}/../escape.txt"},"then":[{"type":"deny","reason":"x"}]}]"#;
    let (brules, bwarn) = parse_rules_json(bad);
    assert!(
        brules.is_empty() && !bwarn.is_empty(),
        "ParentDir traversal via prefix refused at parse"
    );
}

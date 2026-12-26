//! Parser, strict key and budget tests for the generic declarative hook schema.

use serde_json::json;

use super::*;

fn base_rule() -> serde_json::Value {
    json!({
        "id": "r1",
        "event": "PreToolUse",
        "when": {"type": "text_matches", "field": "prompt", "pattern": "secret", "mode": "contains"},
        "then": [{"type": "deny", "reason": "blocked"}]
    })
}

#[test]
fn pg6_parser_loads_canonical_and_alias_rule_shapes() {
    let v = json!({
        "version": 1,
        "hooks": [
            base_rule(),
            {"id": "r2", "on": "UserPromptSubmit", "condition": {"type": "mode_is", "mode": "read_only"},
             "actions": [{"type": "notify", "text": "hi"}]},
            {"event": "Stop", "when": {"all": [{"type": "flag_set", "flag": "a"}, {"not": {"type": "flag_set", "flag": "b"}}]},
             "then": [{"type": "inject_context", "text": "go"}, {"type": "set_flag", "flag": "c"}]}
        ]
    });
    let (rules, warns) = parse_rules_json(&v.to_string());
    assert!(warns.is_empty(), "unexpected warnings: {warns:?}");
    assert_eq!(rules.len(), 3);
    assert_eq!(rules[0].id, "r1");
    assert_eq!(rules[1].id, "r2");
    assert_eq!(rules[1].event, HookEvent::UserPromptSubmit);
    assert_eq!(rules[2].id, "rule-2");
    assert_eq!(rules[2].then.len(), 2);
}

#[test]
fn pg6_text_matches_accepts_mode_and_op_keys() {
    for key in ["mode", "op"] {
        let mut r = base_rule();
        r["when"][key] = json!("regex");
        r["when"]["pattern"] = json!("^a+$");
        let (rules, warns) = parse_rules_values(&[r]);
        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(rules.len(), 1);
    }
}

#[test]
fn pg6_rule_key_preserves_raw_index_for_disabled_hook_ids() {
    let mut bad = base_rule();
    bad["when"] = json!({"type": "unknown_cond"});
    let mut good = base_rule();
    good.as_object_mut().map(|o| o.remove("id"));
    let (rules, warns) = parse_rules_values(&[bad, good]);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].id, "rule-1");
    assert_eq!(warns.len(), 1);
}

#[test]
fn pg6_unknown_keys_and_mutual_exclusion_rejected() {
    assert_eq!(
        parse_rules_values(&[base_rule()]).0.len(),
        1,
        "positive baseline rule must compile"
    );
    let mut r = base_rule();
    r["evnt"] = json!("PreToolUse");
    assert!(parse_rules_values(&[r]).0.is_empty());

    let mut r2 = base_rule();
    r2["when"] = json!({"type": "mode_is", "mode": "auto", "ignoreCase": true});
    assert!(parse_rules_values(&[r2]).0.is_empty());

    let mut r3 = base_rule();
    r3["when"] = json!({"all": [], "type": "mode_is", "mode": "auto"});
    assert!(parse_rules_values(&[r3]).0.is_empty());

    let mut bad_action = base_rule();
    bad_action["then"] = json!([{"type": "write_file", "path": "x"}]);
    assert!(
        parse_rules_values(&[bad_action]).0.is_empty(),
        "non-generic filesystem action must be rejected"
    );
}

#[test]
fn pg6_invalid_single_rule_skipped_and_invalid_file_reported() {
    let mut bad = base_rule();
    bad["event"] = json!("NotAnEvent");
    let (rules, warns) = parse_rules_values(&[bad, base_rule()]);
    assert_eq!(rules.len(), 1);
    assert_eq!(warns.len(), 1);

    let (r0, w0) = parse_rules_json("{bad json");
    assert!(r0.is_empty() && w0.len() == 1);
    let ok = parse_rules_json(&json!({"hooks": [base_rule()]}).to_string());
    assert_eq!(ok.0.len(), 1);
}

#[test]
fn pg6_rule_count_depth_node_and_action_budgets() {
    let items: Vec<serde_json::Value> =
        (0..MAX_RULES_PER_PLUGIN + 3).map(|_| base_rule()).collect();
    let (rules, warns) = parse_rules_values(&items);
    assert_eq!(rules.len(), MAX_RULES_PER_PLUGIN);
    assert!(!warns.is_empty());

    let mut deep = json!({"type": "flag_set", "flag": "x"});
    for _ in 0..5 {
        deep = json!({"not": deep});
    }
    let mut r = base_rule();
    r["when"] = deep;
    assert!(parse_rules_values(&[r]).0.is_empty(), "depth > 4 rejected");

    let make_any = |n: usize| json!({"any": (0..n).map(|i| json!({"type":"flag_set","flag":format!("f{i}")})).collect::<Vec<_>>()});
    let mut ok32 = base_rule();
    ok32["when"] = make_any(31);
    assert_eq!(parse_rules_values(&[ok32]).0.len(), 1, "32 nodes allowed");
    let mut over33 = base_rule();
    over33["when"] = make_any(32);
    assert!(
        parse_rules_values(&[over33]).0.is_empty(),
        "33 nodes rejected"
    );

    let mut empty_a = base_rule();
    empty_a["then"] = json!([]);
    assert!(parse_rules_values(&[empty_a]).0.is_empty());
    let mut four = base_rule();
    four["then"] = json!((0..4)
        .map(|_| json!({"type":"notify","text":"n"}))
        .collect::<Vec<_>>());
    assert_eq!(parse_rules_values(&[four]).0.len(), 1);
    let mut five = base_rule();
    five["then"] = json!((0..5)
        .map(|_| json!({"type":"notify","text":"n"}))
        .collect::<Vec<_>>());
    assert!(parse_rules_values(&[five]).0.is_empty());
}

#[test]
fn pg6_pattern_budget_and_regex_validation() {
    let mut rp = base_rule();
    rp["when"]["pattern"] = json!("a".repeat(MAX_PATTERN_LEN + 1));
    assert!(parse_rules_values(&[rp]).0.is_empty());

    let mut okp = base_rule();
    okp["when"]["pattern"] = json!("a".repeat(MAX_PATTERN_LEN));
    assert_eq!(parse_rules_values(&[okp]).0.len(), 1);

    let mut bad_re = base_rule();
    bad_re["when"]["mode"] = json!("regex");
    bad_re["when"]["pattern"] = json!("([unclosed");
    assert!(parse_rules_values(&[bad_re]).0.is_empty());
}

#[test]
fn pg6_secret_env_and_secret_path_refusals_at_parse_time() {
    for name in [
        "SECRET_TOKEN",
        "API_KEY",
        "DB_PASSWORD",
        "OAUTH_CREDENTIALS",
    ] {
        let r = json!({"id":"e","event":"PreToolUse","when":{"type":"env_equals","name":name,"value":"x"},"then":[{"type":"deny","reason":"x"}]});
        assert!(
            parse_rules_values(&[r]).0.is_empty(),
            "secret env {name} refused"
        );
    }
    let ok = json!({"id":"e","event":"PreToolUse","when":{"type":"env_is_set","name":"HOME"},"then":[{"type":"notify","text":"ok"}]});
    assert_eq!(parse_rules_values(&[ok]).0.len(), 1);

    for p in [
        ".git/config",
        ".ssh/id_rsa",
        "certs/server.pem",
        "keys/app.key",
        "../escape.txt",
        ".env",
    ] {
        let r = json!({"id":"f","event":"PreToolUse","when":{"type":"file_exists","path":p},"then":[{"type":"deny","reason":"x"}]});
        assert!(
            parse_rules_values(&[r]).0.is_empty(),
            "sensitive path {p} refused"
        );
    }
}

#[test]
fn pg6_matcher_anchored_case_insensitive_and_aliases() {
    let mut r = base_rule();
    r["matcher"] = json!("Edit|Write");
    let (rules, warns) = parse_rules_values(&[r]);
    assert!(warns.is_empty(), "{warns:?}");
    let re = rules
        .first()
        .and_then(|r| r.matcher.as_ref())
        .unwrap_or_else(|| panic!("expected rule 0 with compiled matcher"));
    assert!(super::predicate::tool_matcher_matches("edit", re));
    assert!(super::predicate::tool_matcher_matches("Write", re));
    assert!(super::predicate::tool_matcher_matches(
        "str_replace_editor",
        re
    ));
    assert!(!re.is_match("editor_extra"));
}

#[test]
fn pg6_regex_redos_linear_time_and_matching_positive() {
    let r = json!({"id":"re","event":"UserPromptSubmit","when":{"type":"text_matches","field":"prompt","pattern":"^(a+)+$","mode":"regex"},"then":[{"type":"notify","text":"hit"}]});
    let (rules, warns) = parse_rules_values(&[r]);
    assert!(warns.is_empty(), "{warns:?}");
    let fx = super::test_ctx::CtxFixture::new("redos");
    let hay = format!("{}!", "a".repeat(40_000));
    let start = std::time::Instant::now();
    let ctx = fx.context(HookEvent::UserPromptSubmit, &hay);
    let out = evaluate_declarative(
        &rules,
        HookEvent::UserPromptSubmit,
        "pack",
        &ctx,
        &mut HookSessionState::default(),
        &|_| None,
    );
    assert!(start.elapsed().as_secs() < 3);
    assert!(out.notices.is_empty());

    let good_hay = "a".repeat(20_000);
    let ctx_ok = fx.context(HookEvent::UserPromptSubmit, &good_hay);
    let out_ok = evaluate_declarative(
        &rules,
        HookEvent::UserPromptSubmit,
        "pack",
        &ctx_ok,
        &mut HookSessionState::default(),
        &|_| None,
    );
    assert_eq!(out_ok.notices.len(), 1);
}

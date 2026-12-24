//! Slice B2 goal lifecycle and goal-round authority tests.

use serde_json::{json, Value};

use super::goal_ops::{execute_goal_tool, start_next_goal_round, GoalAuthority, GoalStore};

#[test]
fn b2_goal_lifecycle_human_turn_exact_outputs_and_refusals() {
    let store = GoalStore::new();
    let sk = "b2-human-session-a";
    let run = |name: &str, args: Value, auth: GoalAuthority| {
        execute_goal_tool(name, &args, sk, auth, &store)
    };

    let empty = run("get_goal", json!({}), GoalAuthority::DirectHuman).expect("get empty");
    assert_eq!(empty.text, r#"{"goal":null}"#);
    assert_eq!(empty.deferred_notice, None);

    assert_eq!(
        run("create_goal", json!({}), GoalAuthority::DirectHuman).unwrap_err(),
        "invalid arguments: missing required property \"objective\""
    );
    assert_eq!(
        run(
            "create_goal",
            json!({"objective":"   "}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        "goal objective must be a non-empty string"
    );
    assert_eq!(
        run(
            "create_goal",
            json!({"objective":"ok","max_goal_rounds":0}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        "maxGoalRounds must be a positive safe integer"
    );

    let created = run(
        "create_goal",
        json!({"objective":"  Build X  ","max_goal_rounds":10}),
        GoalAuthority::DirectHuman,
    )
    .expect("create");
    assert!(
        created.text.starts_with("{\"goal\":{\"id\":\"goal-"),
        "key order goal first: {}",
        created.text
    );
    assert!(
        created.text.contains(",\"activation\":\"armed\"}"),
        "activation last: {}",
        created.text
    );
    let cv: Value = serde_json::from_str(&created.text).expect("created json");
    let gid = cv["goal"]["id"].as_str().expect("id").to_string();
    assert_eq!(cv["goal"]["objective"], "Build X");
    assert_eq!(cv["goal"]["revision"], 1);
    assert_eq!(cv["goal"]["roundsStarted"], 0);
    assert_eq!(cv["goal"]["phase"], "active");

    assert_eq!(
        run(
            "create_goal",
            json!({"objective":"Second"}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        format!("goal \"{gid}\" already exists with phase \"active\"")
    );
    assert_eq!(
        run("update_goal", json!({"goal_id":gid,"revision":1,"action":"bogus"}), GoalAuthority::DirectHuman).unwrap_err(),
        "invalid arguments: \"action\" must be one of [\"edit\",\"pause\",\"resume\",\"complete\",\"blocked\"]"
    );
    assert_eq!(
        run(
            "update_goal",
            json!({"goal_id":gid,"revision":1.5,"action":"edit","objective":"N"}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        "goal_id must be non-empty and revision must be a positive safe integer"
    );
    assert_eq!(
        run(
            "update_goal",
            json!({"goal_id":gid,"revision":99,"action":"edit","objective":"N"}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        format!("stale goal ref \"{gid}\" revision 99; current is \"{gid}\" revision 1")
    );
    assert_eq!(
        run(
            "update_goal",
            json!({"goal_id":gid,"revision":1,"action":"edit"}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        "goal edit requires objective and/or maxGoalRounds"
    );

    let edited = run(
        "update_goal",
        json!({"goal_id":gid,"revision":1,"action":"edit","objective":"  New obj  "}),
        GoalAuthority::DirectHuman,
    )
    .expect("edit");
    let ev: Value = serde_json::from_str(&edited.text).expect("edit json");
    assert_eq!(ev["goal"]["revision"], 2);
    assert_eq!(ev["goal"]["objective"], "New obj");

    assert_eq!(
        run("update_goal", json!({"goal_id":gid,"revision":2,"action":"pause","objective":"X"}), GoalAuthority::DirectHuman).unwrap_err(),
        "objective and max_goal_rounds are valid only with action edit; blocked_reason is valid only with action blocked"
    );
    let paused = run(
        "update_goal",
        json!({"goal_id":gid,"revision":2,"action":"pause"}),
        GoalAuthority::DirectHuman,
    )
    .expect("pause");
    let pv: Value = serde_json::from_str(&paused.text).expect("pause json");
    assert_eq!(pv["goal"]["phase"], "paused");
    assert_eq!(pv["activation"], "disarmed");

    assert_eq!(
        run(
            "update_goal",
            json!({"goal_id":gid,"revision":3,"action":"resume"}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        "the model cannot resume a paused goal; the user must resume it"
    );
    assert_eq!(
        run(
            "update_goal",
            json!({"goal_id":gid,"revision":3,"action":"complete","blocked_reason":"why"}),
            GoalAuthority::DirectHuman
        )
        .unwrap_err(),
        "blocked_reason is valid only with action blocked"
    );
    let completed = run(
        "update_goal",
        json!({"goal_id":gid,"revision":3,"action":"complete"}),
        GoalAuthority::DirectHuman,
    )
    .expect("complete");
    assert_eq!(
        completed.deferred_notice, None,
        "direct human complete does not defer wrapup"
    );
    let comp_v: Value = serde_json::from_str(&completed.text).expect("complete json");
    assert_eq!(comp_v["goal"]["phase"], "complete");
    assert_eq!(comp_v["activation"], "disarmed");

    // Cross-session isolation.
    let other = execute_goal_tool(
        "get_goal",
        &json!({}),
        "b2-other-session",
        GoalAuthority::DirectHuman,
        &store,
    )
    .expect("other get");
    assert_eq!(other.text, r#"{"goal":null}"#);
}

#[test]
fn b2_goal_round_authority_threshold_and_wrapup() {
    let store = GoalStore::new();
    let sk = "b2-round-session";
    let created = execute_goal_tool(
        "create_goal",
        &json!({"objective":"Ship feature","max_goal_rounds":5}),
        sk,
        GoalAuthority::DirectHuman,
        &store,
    )
    .expect("create");
    let cv: Value = serde_json::from_str(&created.text).expect("json");
    let gid = cv["goal"]["id"].as_str().expect("id").to_string();

    let r1 = start_next_goal_round(sk, &store).expect("round 1 starts");
    assert_eq!(r1.round, 1);
    assert!(r1.prompt.starts_with("<goal_round>\nObjective: \"Ship feature\"\nRound: 1/5\n\nContinue working toward the objective"), "prompt: {}", r1.prompt);
    assert!(r1.prompt.ends_with("\n</goal_round>"));

    // Revision unchanged by round admission, roundsStarted advanced to 1.
    let mid = execute_goal_tool(
        "get_goal",
        &json!({}),
        sk,
        GoalAuthority::DirectHuman,
        &store,
    )
    .expect("get mid");
    let mv: Value = serde_json::from_str(&mid.text).expect("mid json");
    assert_eq!(mv["goal"]["roundsStarted"], 1);
    assert_eq!(mv["goal"]["revision"], 1);

    let goal_auth = |round: u64| GoalAuthority::GoalRound {
        goal_id: gid.clone(),
        revision: 1,
        round,
    };
    assert_eq!(
        execute_goal_tool(
            "create_goal",
            &json!({"objective":"nested"}),
            sk,
            goal_auth(1),
            &store
        )
        .unwrap_err(),
        "this goal operation requires a direct human turn on a top-level agent"
    );
    assert_eq!(
        execute_goal_tool(
            "update_goal",
            &json!({"goal_id":gid,"revision":1,"action":"blocked","blocked_reason":"stuck"}),
            sk,
            goal_auth(1),
            &store
        )
        .unwrap_err(),
        "blocked requires at least 3 consecutive goal rounds; current round is 1"
    );
    // dsh-tool-goal lines 356-361: completionAuthority matches the current session goal
    // (not args.goal_id), then round threshold (line 360) precedes expectCurrent in block (line 361).
    assert_eq!(
        execute_goal_tool(
            "update_goal",
            &json!({"goal_id":"wrong-id","revision":1,"action":"blocked","blocked_reason":"stuck"}),
            sk,
            goal_auth(1),
            &store
        )
        .unwrap_err(),
        "blocked requires at least 3 consecutive goal rounds; current round is 1"
    );
    assert_eq!(
        execute_goal_tool(
            "update_goal",
            &json!({"goal_id":gid,"revision":1,"action":"complete"}),
            sk,
            goal_auth(99),
            &store
        )
        .unwrap_err(),
        "complete and blocked require a direct human turn or the current goal round"
    );

    let r2 = start_next_goal_round(sk, &store).expect("round 2");
    let r3 = start_next_goal_round(sk, &store).expect("round 3");
    assert_eq!((r2.round, r3.round), (2, 3));
    assert_eq!(
        execute_goal_tool(
            "update_goal",
            &json!({"goal_id":"wrong-id","revision":1,"action":"blocked","blocked_reason":"stuck"}),
            sk,
            goal_auth(3),
            &store
        )
        .unwrap_err(),
        format!("stale goal ref \"wrong-id\" revision 1; current is \"{gid}\" revision 1")
    );
    let blocked = execute_goal_tool(
        "update_goal",
        &json!({"goal_id":gid,"revision":1,"action":"blocked","blocked_reason":"needs api key"}),
        sk,
        goal_auth(3),
        &store,
    )
    .expect("blocked at round 3");
    let bv: Value = serde_json::from_str(&blocked.text).expect("blocked json");
    assert_eq!(bv["goal"]["phase"], "blocked");
    assert_eq!(bv["goal"]["blockedReason"]["code"], "model-reported");
    assert_eq!(bv["goal"]["blockedReason"]["message"], "needs api key");
    let wrap = blocked
        .deferred_notice
        .expect("goal-round block defers wrapup notice");
    assert!(
        wrap.starts_with(
            "<goal_blocked>\nObjective: \"Ship feature\"\nBlocked: \"needs api key\"\n"
        ),
        "{wrap}"
    );
    assert!(wrap.ends_with("</goal_blocked>"));
    assert!(
        start_next_goal_round(sk, &store).is_none(),
        "blocked/disarmed goal does not auto-continue"
    );
}

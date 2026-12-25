use super::*;
use tessari_chat_infrastructure::tools::is_read_only;

#[test]
fn test_repeat_chain_resets_on_different_call_and_canonicalizes_key_order() {
    let mut guard = LoopGuard::new();
    assert!(guard
        .observe_call("list_files", r#"{"b":2,"a":1}"#)
        .is_none());
    assert!(guard
        .observe_call("list_files", r#"{ "a": 1, "b": 2 }"#)
        .is_none());

    // A different call in between resets the consecutive chain.
    assert!(guard.observe_call("get_working_dir", "{}").is_none());
    assert!(guard
        .observe_call("list_files", r#"{"a":1,"b":2}"#)
        .is_none());
    assert!(guard.observe_call("list_files", "{}").is_none());

    // Three permutations of the same object keys are ONE chain: 3rd triggers gentle.
    let mut canonical_guard = LoopGuard::new();
    assert!(canonical_guard
        .observe_call("list_files", r#"{"b":2,"a":1}"#)
        .is_none());
    assert!(canonical_guard
        .observe_call("list_files", r#"{ "a": 1, "b": 2 }"#)
        .is_none());
    assert!(canonical_guard
        .observe_call("list_files", r#"{"a":1,"b":2}"#)
        .is_some());
}

#[test]
fn test_third_consecutive_repeat_gives_gentle_reminder_fifth_detailed_no_stop() {
    let mut guard = LoopGuard::new();
    let mut reminders = Vec::new();
    for round in 1..=8 {
        if let Some(text) = guard.observe_call("list_files", "{}") {
            reminders.push((round, text));
        }
    }
    let rounds: Vec<u32> = reminders.iter().map(|(r, _)| *r).collect();
    assert_eq!(
        rounds,
        vec![3, 5, 8],
        "DSH default thresholds [3, 5, 8]: {reminders:?}"
    );
    assert!(reminders[0]
        .1
        .contains("repeating the exact same tool call"));
    assert!(reminders[1].1.contains("consecutive_calls: 5"));
    assert!(reminders[1].1.contains("list_files"));
}

#[test]
fn test_progress_guard_allows_long_productive_work() {
    let mut guard = LoopGuard::new();
    for step in 0..30 {
        let path = format!("file_{step}.txt");
        let content = format!("unique content {step}");
        guard.observe_call("read_file", &path);
        guard.observe_result("read_file", &path, false, &content);
        assert_eq!(guard.end_step(), None, "step {step} made new progress");
    }
}

#[test]
fn test_progress_guard_stops_repeated_work_after_four_repeats() {
    let mut guard = LoopGuard::new();
    // Strata initializes sinceNew=1 on the first new result, so the 4th
    // identical result reaches REPEATED_RESULT_LIMIT = 4 ("Four copies").
    for repeat in 0..4 {
        guard.observe_call("list_files", "{}");
        guard.observe_result("list_files", "{}", false, "(empty)");
        let outcome = guard.end_step();
        if repeat < 3 {
            assert_eq!(outcome, None, "result {} still below limit", repeat + 1);
        } else {
            assert_eq!(outcome, Some(LoopStop::RepeatedWork));
        }
    }
}

#[test]
fn test_progress_guard_stops_no_progress_after_twelve_error_steps() {
    let mut guard = LoopGuard::new();
    for step in 0..12 {
        let path = format!("missing_{step}.txt");
        guard.observe_result("read_file", &path, true, "error: not found");
        let outcome = guard.end_step();
        if step < 11 {
            assert_eq!(outcome, None);
        } else {
            assert_eq!(outcome, Some(LoopStop::NoProgress));
        }
    }
}

#[test]
fn test_alternating_ab_with_no_new_results_stops_as_no_progress() {
    let mut guard = LoopGuard::new();
    let mut stop_at = None;
    for step in 1..=20 {
        let (name, args) = if step % 2 == 1 {
            ("list_files", "{\"path\":\"a\"}")
        } else {
            ("dir_tree", "{\"path\":\"b\"}")
        };
        guard.observe_result(name, args, false, "same old answer");
        if let Some(reason) = guard.end_step() {
            stop_at = Some((step, reason));
            break;
        }
    }
    // Alternating A,B reaches 4 accumulated repeats on B at step 8 (Strata sinceNew map semantics).
    assert_eq!(stop_at, Some((8, LoopStop::RepeatedWork)));
}

#[test]
fn test_recovery_budgets_share_two_prompt_cap_and_tool_fixes_reset_on_success() {
    let mut guard = LoopGuard::new();
    // Unread fix 1 -> nudge; a successful tool resets consecutive fix count.
    match guard.request_recovery(true) {
        RecoveryDecision::Nudge(text) => assert!(text.contains("could not be read")),
        other => panic!("expected nudge 1, got {other:?}"),
    }
    guard.observe_result("read_file", "{}", false, "file content ok");
    // Recovery prompt 2 (shared budget now exhausted after this one).
    match guard.request_recovery(true) {
        RecoveryDecision::Nudge(_) => {}
        other => panic!("expected nudge 2, got {other:?}"),
    }
    // Third attempt exceeds shared MAX_RECOVERY_PROMPTS = 2.
    assert_eq!(
        guard.request_recovery(false),
        RecoveryDecision::Stop(LoopStop::RecoveryLimit)
    );

    // Two malformed fixes in a row with NO successful tool call in between hit MAX_TOOL_FIXES.
    let mut guard2 = LoopGuard::new();
    assert!(matches!(
        guard2.request_recovery(true),
        RecoveryDecision::Nudge(_)
    ));
    assert!(matches!(
        guard2.request_recovery(true),
        RecoveryDecision::Nudge(_)
    ));
    assert_eq!(
        guard2.request_recovery(true),
        RecoveryDecision::Stop(LoopStop::ToolFixLimit)
    );
}

#[test]
fn test_tool_error_result_detects_nonzero_exit_and_error_prefix() {
    assert!(!is_tool_error_result("run_command", "fine\n[exit 0]"));
    assert!(is_tool_error_result("run_command", "bad\n[exit 1]"));
    assert!(is_tool_error_result("run_command", "killed\n[exit signal]"));
    assert!(!is_tool_error_result(
        "run_command",
        "mentions [exit 1] mid line"
    ));
    assert!(is_tool_error_result("read_file", "error: no such file"));
    assert!(!is_tool_error_result("list_files", "a.txt\nb.txt"));
}

#[test]
fn test_offered_tools_match_composer_mode() {
    assert!(offered_tools_for_mode(ComposerMode::ChatOnly).is_empty());

    let read_only = offered_tools_for_mode(ComposerMode::ReadOnly);
    assert!(!read_only.is_empty());
    assert!(read_only.iter().all(|t| is_read_only(&t.name)));
    assert!(!read_only.iter().any(|t| t.name == "write"
        || t.name == "edit"
        || t.name == "bash"
        || t.name == "job_kill"));
    assert!(read_only.iter().any(|t| t.name == "job_output"));
    assert!(read_only.iter().any(|t| t.name == "job_list"));
    // draw_table and ReportFindings are read-only offered schemas on top of 22 Strata read-only dsh.
    assert_eq!(
        read_only.len(),
        24,
        "22 Strata read-only + draw_table + ReportFindings = 24"
    );
    assert!(read_only.iter().any(|t| t.name == "draw_table"));

    for mode in [ComposerMode::Auto, ComposerMode::AskFirst] {
        let tools = offered_tools_for_mode(mode);
        assert_eq!(
            tools.len(),
            39,
            "offered tools = 35 dsh + read_skill_ref + draw_table + NotebookEdit + ReportFindings"
        );
        assert!(tools.iter().any(|t| t.name == "draw_table"));
    }
}

#[test]
fn test_agent_system_prompt_carries_os_working_dir_and_completion_rule() {
    let chat_only = agent_system_prompt_for(ComposerMode::ChatOnly, Some("/tmp/x"))
        .expect("built-in prompt always present, even in ChatOnly");
    assert!(!chat_only.trim().is_empty());
    let prompt = agent_system_prompt_for(ComposerMode::Auto, Some("/tmp/work-x")).expect("prompt");
    assert!(prompt.contains("/tmp/work-x"));
    assert!(prompt.contains("Never end a turn right after a tool result"));
    assert!(prompt.contains("todo_write"));
    #[cfg(target_os = "macos")]
    assert!(prompt.contains("macOS"));
    assert!(!prompt.starts_with("[system]"));
}

#[test]
fn test_builtin_prompt_for_every_mode_uses_dsh_names_and_sections() {
    for mode in [
        ComposerMode::ChatOnly,
        ComposerMode::ReadOnly,
        ComposerMode::AskFirst,
        ComposerMode::Auto,
    ] {
        let text = agent_system_prompt_for(mode, Some("/tmp/wd-x")).expect("always non-empty");
        assert!(text.contains("/tmp/wd-x"));
        for old in [
            "list_files",
            "find_files",
            "search_in_files",
            "run_command",
            "list_skills",
        ] {
            assert!(
                !text.contains(old),
                "old tool name {old} leaked in prompt: {text}"
            );
        }
        if mode != ComposerMode::ChatOnly {
            for needle in [
                "Use the read tool — not shell commands like cat, sed, head, or tail",
                "Use the glob tool — not shell find",
                "Use the grep tool — not shell grep or rg",
                "Check the [exit code: N] marker on every bash result",
                "Read a file before editing it",
                "`skill`",
                "read_skill_ref",
            ] {
                assert!(
                    text.contains(needle),
                    "missing dsh guidance {needle} in {mode:?}"
                );
            }
        }
    }
}

#[test]
fn test_bash_exit_code_marker_detected_as_tool_error() {
    assert!(is_tool_error_result("bash", "out\n[exit code: 2]"));
    assert!(
        is_tool_error_result("bash", "[timed out after 120000ms]")
            || is_tool_error_result("bash", "bad\n[exit code: 1]")
    );
    assert!(!is_tool_error_result("bash", "ok output"));
}

#[test]
fn test_no_such_tool_correction_lists_tools_and_suggests_close_match() {
    let declared = vec![
        "read_file".to_string(),
        "write_file".to_string(),
        "list_files".to_string(),
    ];
    let text = no_such_tool_correction("read_fiel", &declared);
    assert!(text.contains("Tool error: no such tool: read_fiel. Nothing was run."));
    assert!(text.contains("read_file, write_file, list_files"));
    assert!(text.contains("Did you mean read_file?"), "{text}");

    let far = no_such_tool_correction("zzzzzzzzz", &declared);
    assert!(!far.contains("Did you mean"), "{far}");
}

#[test]
fn clean_assistant_text_removes_closed_and_unclosed_tool_call_markup() {
    let mixed = "Let me check. <tool_call><function=read_limit><parameter=limit>200</parameter></function></tool_call> Done.";
    let cleaned = clean_assistant_text(mixed);
    assert!(
        cleaned.contains("Let me check.") && cleaned.contains("Done."),
        "{cleaned}"
    );
    assert!(
        !cleaned.contains("<tool_call>") && !cleaned.contains("read_limit"),
        "{cleaned}"
    );
    let unclosed = clean_assistant_text("Intro\n<tool_call><function=read>\nraw json");
    assert_eq!(unclosed, "Intro\n");
}

#[test]
fn builtin_prompt_is_compact_and_explicit_about_task_and_folder() {
    let p = agent_system_prompt_for(ComposerMode::Auto, Some("/tmp/work-y")).expect("prompt");
    assert!(p.contains("Working folder: /tmp/work-y"), "{p}");
    assert!(p.contains("never a system prompt"), "{p}");
    assert!(p.contains("description") && p.contains("command"), "{p}");
    // Budget 4250: 13 verbatim dsh prompt sections added across B3-B6 plus smaller-module guidance.
    assert!(
        p.len() < 4250,
        "built-in prompt should stay bounded with exact dsh sections, got {} chars",
        p.len()
    );
}

#[test]
fn clean_assistant_text_preserves_preamble_spacing_verbatim() {
    assert_eq!(clean_assistant_text("Let me check. "), "Let me check. ");
    let c = clean_assistant_text("Before <tool_call><function=read></function></tool_call> after");
    assert_eq!(c, "Before  after");
}

#[test]
fn builtin_prompt_encourages_smaller_modules_for_large_writes_within_budget() {
    let p = agent_system_prompt_for(ComposerMode::Auto, Some("/tmp/work-y")).expect("prompt");
    assert!(
        p.contains("smaller modules"),
        "prompt must guide local models to write large code as smaller modules (prompt len={}): {p}",
        p.len()
    );
    assert!(
        p.len() < 4250,
        "prompt exceeds 4100 byte budget: {}",
        p.len()
    );
}

#[test]
fn notebook_and_findings_prompt_guidance_present_outside_chat_only() {
    for mode in [
        ComposerMode::ReadOnly,
        ComposerMode::AskFirst,
        ComposerMode::Auto,
    ] {
        let p = agent_system_prompt_for(mode, Some("/tmp/work-y")).unwrap_or_default();
        assert!(
            p.contains("NotebookEdit"),
            "{mode:?} prompt mentions NotebookEdit"
        );
        assert!(
            p.contains("ReportFindings"),
            "{mode:?} prompt mentions ReportFindings"
        );
    }
    let c =
        agent_system_prompt_for(ComposerMode::ChatOnly, Some("/tmp/work-y")).unwrap_or_default();
    assert!(
        !c.contains("NotebookEdit") && !c.contains("ReportFindings"),
        "Chat only prompt omits external tool guidance"
    );
}

#[test]
fn draw_table_prompt_guidance_present_in_non_chat_only_modes_only() {
    for mode in [
        ComposerMode::Auto,
        ComposerMode::AskFirst,
        ComposerMode::ReadOnly,
    ] {
        let prompt = agent_system_prompt_for(mode, Some("/tmp/work")).expect("prompt");
        assert!(
            prompt.contains("draw_table"),
            "{mode:?} prompt missing draw_table guidance"
        );
    }
    let chat_only =
        agent_system_prompt_for(ComposerMode::ChatOnly, Some("/tmp/work")).expect("prompt");
    assert!(
        !chat_only.contains("draw_table"),
        "Chat only prompt must not guide draw_table"
    );
}

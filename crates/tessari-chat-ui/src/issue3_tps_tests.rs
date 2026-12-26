//! ISSUE-20261226-3 W9 pure throughput and finished-stats tests with synthetic clock math.
//! Field convention for the active-generation stopwatch on StreamingReply:
//! - started_millis: pause-adjusted active timeline anchor (pause durations added on resume)
//! - first_token_millis: Some(active_span_marker) while generating, None while paused for tools
//! - last_token_millis: pause begin timestamp while paused

use crate::app::{AppState, Message};

#[test]
fn issue3_tps_paused_and_active_spans_use_total_output_and_active_ms() {
    let mut state = AppState::default();
    state.update(Message::ReplyStarted);

    // Paused during tool execution: active span ran from 0 to 200_000 ms, tool pause
    // started at 200_000 ms. At now=250_000 (50s into tool run) rate must be frozen
    // and computed from total generated tokens (50_600 incl. reasoning), not
    // visible_tokens() (3_600) over wall 250s.
    let tps_paused = {
        let r = state
            .streaming
            .as_mut()
            .unwrap_or_else(|| panic!("streaming active"));
        r.tokens = 50_600;
        r.reported_completion_tokens = 50_600;
        r.reported_reasoning_tokens = 47_000;
        r.started_millis = 0;
        r.first_token_millis = None;
        r.last_token_millis = 200_000;
        r.tokens_per_second(250_000)
    };
    assert!(
        (tps_paused - 253.0).abs() < 1e-6,
        "paused tps must equal 50_600 tokens / 200s active = 253.0 tok/s, got {tps_paused}"
    );

    // Resumed round 2: pause of 200_000 ms folded into anchor started_millis=200_000;
    // now=466_000 -> active generation = 266_000 ms (200s round 1 + 66s round 2),
    // excluding 200s tool wait. Total output = 50_600 tokens -> 190.2255... tok/s.
    let tps_active = {
        let r = state
            .streaming
            .as_mut()
            .unwrap_or_else(|| panic!("streaming active"));
        r.started_millis = 200_000;
        r.first_token_millis = Some(400_000);
        r.last_token_millis = 466_000;
        r.tokens_per_second(466_000)
    };
    let expected = 50_600.0 / 266.0;
    assert!(
        (tps_active - expected).abs() < 1e-6,
        "active tps must equal 50_600 / 266s = {expected:.4} tok/s, got {tps_active}"
    );
}

#[test]
fn issue3_tps_reducer_pauses_on_reply_tool_and_resumes_on_generation() {
    let mut state = AppState::default();
    state.update(Message::ReplyStarted);
    let active_after_start = state
        .streaming
        .as_ref()
        .is_some_and(|r| r.first_token_millis.is_some());
    assert!(
        active_after_start,
        "generation clock must start active on ReplyStarted"
    );

    state.update(Message::ReplyReasoning {
        delta: "thinking".to_string(),
    });
    assert!(
        state
            .streaming
            .as_ref()
            .is_some_and(|r| r.first_token_millis.is_some()),
        "reasoning deltas are generation activity"
    );

    state.update(Message::ReplyTool {
        name: "read".to_string(),
        target: "a.rs".to_string(),
        arguments: "{}".to_string(),
    });
    assert!(
        state
            .streaming
            .as_ref()
            .is_some_and(|r| r.first_token_millis.is_none()),
        "ReplyTool must pause generation clock during tool execution"
    );

    state.update(Message::ReplyToken {
        delta: String::new(),
    });
    assert!(
        state
            .streaming
            .as_ref()
            .is_some_and(|r| r.first_token_millis.is_none()),
        "empty ReplyToken delta during tool phase must not reopen clock"
    );

    state.update(Message::ReplyReasoning {
        delta: "second round thinking".to_string(),
    });
    assert!(
        state
            .streaming
            .as_ref()
            .is_some_and(|r| r.first_token_millis.is_some()),
        "reasoning delta resumes generation clock after tool round"
    );

    state.update(Message::ReplyTool {
        name: "bash".to_string(),
        target: "ls".to_string(),
        arguments: "{}".to_string(),
    });
    assert!(
        state
            .streaming
            .as_ref()
            .is_some_and(|r| r.first_token_millis.is_none()),
        "second tool call pauses clock again"
    );
    state.update(Message::ReplyToken {
        delta: "answer".to_string(),
    });
    assert!(
        state
            .streaming
            .as_ref()
            .is_some_and(|r| r.first_token_millis.is_some()),
        "visible token delta resumes generation clock"
    );
}

#[test]
fn issue3_finished_stats_use_total_generated_tokens_over_active_time() {
    let mut state = AppState::default();
    state.update(Message::ReplyStarted);
    // Set an exact 10s already-paused active span far from wall now so both pre-fix
    // wall-clock fallback and post-fix formula are deterministic regardless of
    // execution time between statements.
    let base = state
        .streaming
        .as_ref()
        .map(|r| r.started_millis)
        .unwrap_or(0);
    {
        let r = state
            .streaming
            .as_mut()
            .unwrap_or_else(|| panic!("streaming active"));
        r.reported_completion_tokens = 100;
        r.reported_reasoning_tokens = 40;
        r.reasoning_tokens = 40;
        r.tokens = 100;
        r.started_millis = base - 50_000;
        r.last_token_millis = base - 40_000;
        r.first_token_millis = None;
    }
    state.update(Message::ReplyFinished);
    assert_eq!(
        state.last_tok_per_second,
        Some(10.0),
        "paused 10s active span with 100 output tokens must finish at exact 10.0 tok/s"
    );
    let stats = state
        .last_reply_stats
        .unwrap_or_else(|| panic!("last_reply_stats recorded"));
    assert_eq!(
        stats.0, 100,
        "finished stats token figure must share tps numerator (total output 100), got {}",
        stats.0
    );
    assert!(
        (stats.1 - 10.0).abs() < 1e-9 && stats.3 == 40,
        "finished stats must keep tps 10.0 and reasoning sub-count 40: {stats:?}"
    );
}

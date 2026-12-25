//! Pure contract tests for Server settings, translators, snippets and telemetry.

use std::sync::Arc;

use crate::engines::decode_tool_turn_record;
use serde_json::{json, Value};
use tessari_chat_core::chats::Role;

use super::{anthropic, responses};
use super::{
    build_anthropic_message, build_responses_object, curl_anthropic, curl_chat_completions,
    curl_responses, parse_anthropic_count_tokens, parse_anthropic_messages,
    parse_responses_request, ActivityStats, RequestFilter, RequestStatus, RequestTelemetry,
};
use tessari_chat_core::engines::EngineEvent;

fn parse_frames(frames: &[String]) -> Vec<Value> {
    frames
        .iter()
        .filter(|f| !f.contains("[DONE]"))
        .map(|f| {
            let data = f
                .lines()
                .find_map(|l| l.strip_prefix("data: "))
                .expect("every non-DONE frame has data: line");
            serde_json::from_str::<Value>(data).expect("frame data is valid JSON")
        })
        .collect()
}

#[test]
fn anthropic_parse_message_sse_and_count_tokens() {
    let body = json!({
        "model": "test-model",
        "max_tokens": 512,
        "stream": true,
        "system": [{"type": "text", "text": "Sys A"}, {"type": "text", "text": "Sys B"}],
        "messages": [
            {"role": "user", "content": "Find rust files"},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "hmm"},
                {"type": "text", "text": "ok"},
                {"type": "tool_use", "id": "toolu_1", "name": "glob", "input": {"pattern": "*.rs"}}
            ]},
            {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "found.rs"}]}
        ],
        "tools": [{"name": "glob", "description": "Find", "input_schema": {"type": "object"}}]
    })
    .to_string();
    let p = parse_anthropic_messages(body.as_bytes()).expect("valid anthropic request");
    assert_eq!(p.max_tokens, 512);
    assert!(p.stream);
    assert_eq!(p.tools.len(), 1);
    assert_eq!(p.tools[0].name, "glob");
    assert!(p.messages[0].content().contains("Sys A") && p.messages[0].content().contains("Sys B"));
    let turn_idx = p
        .messages
        .iter()
        .position(|m| m.content().starts_with('\u{2692}'))
        .expect("tool turn");
    assert_eq!(p.messages[turn_idx].reasoning(), Some("hmm"));
    let (_, calls) = decode_tool_turn_record(p.messages[turn_idx].content()).expect("decode");
    assert_eq!(calls[0].id.as_deref(), Some("toolu_1"));
    assert_eq!(calls[0].name, "glob");
    assert!(p.messages[turn_idx + 1].content().contains("found.rs"));
    assert!(p.messages[turn_idx + 1].content().contains("glob"));

    assert!(
        parse_anthropic_messages(br#"{"model":"m","messages":[{"role":"user","content":"hi"}]}"#)
            .is_err(),
        "max_tokens required"
    );
    assert!(parse_anthropic_messages(
        br#"{"model":"m","max_tokens":0,"messages":[{"role":"user","content":"hi"}]}"#
    )
    .is_err());

    let ct_small = parse_anthropic_count_tokens(
        br#"{"model":"m","messages":[{"role":"user","content":"abcd"}]}"#,
    )
    .expect("count tokens small");
    let long_text = "a".repeat(400);
    let long_body =
        json!({"model":"m","messages":[{"role":"user","content":long_text}]}).to_string();
    let ct_large = parse_anthropic_count_tokens(long_body.as_bytes()).expect("count tokens large");
    let v_small: Value = serde_json::from_slice(&ct_small).expect("ct small json");
    let v_large: Value = serde_json::from_slice(&ct_large).expect("ct large json");
    let n_small = v_small["input_tokens"].as_u64().unwrap_or(0);
    let n_large = v_large["input_tokens"].as_u64().unwrap_or(0);
    assert!(
        n_small >= 1 && n_large >= n_small + 90,
        "deterministic monotonic token estimate: {n_small} -> {n_large}"
    );

    let reply = super::CollectedReply {
        text: "Hello".to_string(),
        prompt_tokens: 7,
        completion_tokens: 11,
        finish_reason: "stop".to_string(),
        ..Default::default()
    };
    let m: Value = serde_json::from_slice(&build_anthropic_message("msg_1", "test-model", &reply))
        .expect("anthropic msg json");
    assert_eq!(m["type"], "message");
    assert_eq!(m["role"], "assistant");
    assert_eq!(m["content"][0]["type"], "text");
    assert_eq!(m["content"][0]["text"], "Hello");
    assert_eq!(m["stop_reason"], "end_turn");
    assert_eq!(m["usage"]["input_tokens"], 7);
    assert_eq!(m["usage"]["output_tokens"], 11);
    assert!(
        m["usage"].get("prompt_tokens").is_none(),
        "OpenAI usage key leaked into Anthropic usage"
    );

    let mut trep = reply.clone();
    trep.calls = vec![(
        "toolu_9".to_string(),
        "read".to_string(),
        "{\"file_path\":\"a.rs\"}".to_string(),
    )];
    let tm: Value = serde_json::from_slice(&build_anthropic_message("msg_2", "test-model", &trep))
        .expect("anthropic tool msg");
    assert_eq!(tm["stop_reason"], "tool_use");
    let tu = tm["content"]
        .as_array()
        .expect("content blocks")
        .iter()
        .find(|b| b["type"] == "tool_use")
        .expect("tool_use block");
    assert_eq!(tu["input"]["file_path"], "a.rs");
    assert!(
        tu["input"].is_object(),
        "tool_use input must be object, not string"
    );

    let mut sse = anthropic::AnthropicSseState::new("msg_3", "test-model");
    let mut frames = sse.start();
    frames.extend(sse.on_event(&EngineEvent::Token {
        delta: "Hel".to_string(),
    }));
    frames.extend(sse.on_event(&EngineEvent::Usage {
        prompt_tokens: 7,
        completion_tokens: 11,
        reasoning_tokens: 0,
    }));
    frames.extend(sse.on_event(&EngineEvent::FinishReason {
        reason: "stop".to_string(),
    }));
    frames.extend(sse.finish());
    let evs = parse_frames(&frames);
    let types: Vec<&str> = evs.iter().filter_map(|v| v["type"].as_str()).collect();
    assert_eq!(types.first().copied(), Some("message_start"));
    assert_eq!(types.last().copied(), Some("message_stop"));
    assert!(types.contains(&"content_block_start") && types.contains(&"content_block_stop"));
    let md = evs
        .iter()
        .find(|v| v["type"] == "message_delta")
        .expect("message_delta");
    assert_eq!(
        md["usage"]["output_tokens"], 11,
        "message_delta must use real completion_tokens, not word count"
    );
    assert_eq!(md["delta"]["stop_reason"], "end_turn");
}

#[test]
fn responses_parse_object_and_sse_shapes() {
    let body = json!({
        "model": "test-model",
        "instructions": "Be concise",
        "stream": true,
        "input": [
            {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Find files"}]},
            {"type": "function_call", "call_id": "call_a", "name": "glob", "arguments": "{\"pattern\":\"*.rs\"}"},
            {"type": "function_call", "call_id": "call_b", "name": "glob", "arguments": "{\"pattern\":\"*.toml\"}"},
            {"type": "function_call_output", "call_id": "call_a", "output": "a.rs"},
            {"type": "function_call_output", "call_id": "call_b", "output": "Cargo.toml"}
        ],
        "tools": [{"type": "function", "name": "glob", "description": "Glob", "parameters": {"type": "object"}}]
    })
    .to_string();
    let p = parse_responses_request(body.as_bytes()).expect("responses parse");
    assert!(p.stream && p.tools.len() == 1);
    assert!(p.messages[0].role() == Role::System && p.messages[0].content().contains("Be concise"));
    let ti = p
        .messages
        .iter()
        .position(|m| m.content().starts_with('\u{2692}'))
        .expect("turn");
    let (_, calls) = decode_tool_turn_record(p.messages[ti].content()).expect("decode");
    assert_eq!(
        calls.len(),
        2,
        "consecutive function_call items grouped into one turn"
    );
    assert_eq!(calls[0].id.as_deref(), Some("call_a"));
    assert_eq!(calls[1].id.as_deref(), Some("call_b"));
    assert!(
        p.messages[ti + 1].content().contains("a.rs")
            && p.messages[ti + 2].content().contains("Cargo.toml")
    );
    assert!(parse_responses_request(br#"{"model":"m"}"#).is_err());

    let reply = super::CollectedReply {
        text: "Done".to_string(),
        prompt_tokens: 10,
        completion_tokens: 4,
        finish_reason: "stop".to_string(),
        ..Default::default()
    };
    let obj: Value = serde_json::from_slice(&build_responses_object(
        "resp_1",
        1700000000,
        "test-model",
        &reply,
    ))
    .expect("responses obj");
    assert_eq!(obj["object"], "response");
    assert_eq!(obj["status"], "completed");
    assert_eq!(obj["output"][0]["type"], "message");
    assert_eq!(obj["output"][0]["content"][0]["type"], "output_text");
    assert_eq!(obj["output"][0]["content"][0]["text"], "Done");
    assert_eq!(obj["usage"]["input_tokens"], 10);
    assert_eq!(obj["usage"]["output_tokens"], 4);

    let mut sse = responses::ResponsesSseState::new("resp_2", "test-model");
    let mut frames = sse.start();
    frames.extend(sse.on_event(&EngineEvent::Token {
        delta: "Hello".to_string(),
    }));
    frames.extend(sse.on_event(&EngineEvent::ToolCall {
        id: "call_x".to_string(),
        name: "glob".to_string(),
        arguments: "{\"pattern\":\"*\"}".to_string(),
    }));
    frames.extend(sse.on_event(&EngineEvent::Usage {
        prompt_tokens: 10,
        completion_tokens: 4,
        reasoning_tokens: 0,
    }));
    frames.extend(sse.finish());
    let evs = parse_frames(&frames);
    assert_eq!(
        evs.first().and_then(|v| v["type"].as_str()),
        Some("response.created")
    );
    assert_eq!(
        evs.last().and_then(|v| v["type"].as_str()),
        Some("response.completed")
    );
    let mut prev_seq = -1i64;
    let real_frames: Vec<&String> = frames.iter().filter(|f| !f.contains("[DONE]")).collect();
    assert_eq!(real_frames.len(), evs.len());
    for (frame, ev) in real_frames.iter().zip(evs.iter()) {
        let seq = ev["sequence_number"].as_i64().unwrap_or(-1);
        assert!(
            seq > prev_seq,
            "sequence_number must strictly increase: {seq} after {prev_seq}"
        );
        prev_seq = seq;
        let ev_header = frame
            .lines()
            .find_map(|l| l.strip_prefix("event: "))
            .expect("event header");
        assert_eq!(
            ev["type"].as_str(),
            Some(ev_header),
            "event: header mismatch {ev}"
        );
    }
    let completed = evs.last().expect("completed event");
    let out_arr = completed["response"]["output"]
        .as_array()
        .expect("response.output array");
    assert!(out_arr
        .iter()
        .any(|i| i["type"] == "function_call" && i["call_id"] == "call_x"));
    assert_eq!(completed["response"]["usage"]["output_tokens"], 4);
}

#[test]
fn telemetry_ring_redaction_raii_and_loss_accounting() {
    let tel = Arc::new(RequestTelemetry::new());
    let secret = "topsecretkey123";
    let g1 = tel.begin(
        "chat/completions",
        "127.0.0.1",
        "m",
        "my key is topsecretkey123",
        Some(secret),
    );
    let g2 = tel.begin("messages", "127.0.0.1", "m", "hello", Some(secret));
    let g3 = tel.begin(
        "chat/completions",
        "127.0.0.1",
        "m",
        "drop me",
        Some(secret),
    );
    let (st, rows) = tel.snapshot(RequestFilter::All, "");
    assert_eq!(st.in_flight, 3);
    assert_eq!(st.requests, 3);
    assert!(rows.iter().all(|r| !r.prompt_preview.contains(secret)));
    assert!(rows.iter().any(|r| r.prompt_preview.contains("[redacted]")));

    g1.complete(10, 20, 100, Some(20), "ok one", Some(secret));
    g2.complete(5, 20, 200, Some(25), "ok two", Some(secret));
    drop(g3); // aborted in-flight guard must still release in_flight via RAII Drop

    let (st2, _rows2) = tel.snapshot(RequestFilter::All, "");
    assert_eq!(st2.in_flight, 0, "dropped guard released in_flight");
    assert_eq!(st2.completed, 2);
    assert_eq!(
        st2.errors, 1,
        "dropped guard recorded aborted/error outcome"
    );
    assert_eq!(st2.requests, 3);
    assert!(
        (st2.avg_latency_ms - 150.0).abs() < 0.01,
        "avg latency over completed requests = 150ms, got {}",
        st2.avg_latency_ms
    );

    // Filter + search on explicit failures
    let g4 = tel.begin("messages", "127.0.0.1", "m-err", "bad prompt", None);
    g4.fail("boom happened", 50, None);
    let (_, errs) = tel.snapshot(RequestFilter::Errors, "");
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].status, RequestStatus::Error);
    let (_, searched) = tel.snapshot(RequestFilter::All, "boom");
    assert_eq!(searched.len(), 1, "search matches error text");
    let (_, none_q) = tel.snapshot(RequestFilter::All, "zzz-not-present");
    assert!(none_q.is_empty());

    tel.clear();
    let (stc, rowsc) = tel.snapshot(RequestFilter::All, "");
    assert_eq!(stc.requests, 0);
    assert_eq!(stc.completed, 0);
    assert_eq!(stc.errors, 0);
    assert!(rowsc.is_empty());

    // 520 sequential completions: bounded ring keeps 500 rows, cumulative counters keep all 520.
    for _ in 0..520 {
        let g = tel.begin("chat/completions", "127.0.0.1", "m", "p", None);
        g.complete(1, 2, 10, None, "r", None);
    }
    let (sts, rowss) = tel.snapshot(RequestFilter::All, "");
    assert_eq!(rowss.len(), 500, "ring bounded to 500 records");
    assert_eq!(sts.requests, 520);
    assert_eq!(sts.completed, 520);
    assert_eq!(sts.in_flight, 0);
    assert_eq!(rowss[0].seq, 520, "newest-first ring order");

    let _unused: ActivityStats = sts;
}

#[test]
fn curl_snippets_carry_expected_urls_and_headers() {
    let c1 = curl_chat_completions("http://127.0.0.1:48731", "/v1", "model x", Some("k-1"));
    assert!(
        c1.contains("http://127.0.0.1:48731/v1/chat/completions"),
        "{c1}"
    );
    assert!(c1.contains("Authorization: Bearer k-1"), "{c1}");
    assert!(c1.contains("model x"), "{c1}");
    let c2 = curl_responses("http://127.0.0.1:48731", "/v1", "model x", None);
    assert!(c2.contains("http://127.0.0.1:48731/v1/responses"), "{c2}");
    assert!(
        !c2.contains("Bearer"),
        "no auth header when key absent: {c2}"
    );
    let c3 = curl_anthropic("http://127.0.0.1:48731", "/v1", "model x", Some("k-1"));
    assert!(c3.contains("http://127.0.0.1:48731/v1/messages"), "{c3}");
    assert!(
        c3.contains("x-api-key") && c3.contains("anthropic-version"),
        "{c3}"
    );
}

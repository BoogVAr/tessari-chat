//! Pure contract tests for Server settings, translators, snippets and telemetry.

use crate::engines::decode_tool_turn_record;
use serde_json::{json, Value};
use tessari_chat_core::chats::Role;

use super::openai;
use super::{
    build_openai_completion, is_allowed_cors_origin, is_valid_host_header, parse_openai_chat,
    ServerError, ServerSettings,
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
fn server_settings_defaults_validation_and_secret_redaction() {
    let cfg: ServerSettings = serde_json::from_str("{}").expect("empty object defaults");
    assert_eq!(cfg.port, 48731);
    assert_eq!(cfg.api_prefix, "/v1");
    assert_eq!(cfg.host, "127.0.0.1");
    assert_eq!(cfg.max_in_flight, 4);
    assert_eq!(cfg.rate_limit_per_min, 120);
    assert_eq!(cfg.max_body_bytes, 8_388_608);
    assert_eq!(cfg.request_timeout_secs, 600);
    assert!(cfg.validate().is_ok());
    assert!(cfg.is_loopback_bind());
    assert_eq!(cfg.base_url_for_port(1234), "http://127.0.0.1:1234/v1");
    assert_eq!(cfg.bare_url_for_port(1234), "http://127.0.0.1:1234");

    let mut bad = cfg.clone();
    for p in ["", "v1", "/", "/a b", "/a?b"] {
        bad.api_prefix = p.to_string();
        assert!(bad.validate().is_err(), "prefix {p:?} must fail validation");
    }
    bad = cfg.clone();
    bad.api_prefix = "/api/v1/".to_string();
    assert!(bad.validate().is_ok());
    assert_eq!(bad.normalized_prefix(), "/api/v1");
    assert_eq!(bad.base_url_for_port(1234), "http://127.0.0.1:1234/api/v1");

    for host in ["0.0.0.0", "192.168.1.5"] {
        let mut lan = cfg.clone();
        lan.host = host.to_string();
        assert!(!lan.is_loopback_bind());
        assert!(
            lan.validate().is_err(),
            "non-loopback {host} without key refused"
        );
        lan.api_key = "k".to_string();
        assert!(lan.validate().is_ok(), "non-loopback with key allowed");
    }
    let mut share = cfg.clone();
    share.share_lan = true;
    assert!(!share.is_loopback_bind());
    assert!(share.validate().is_err(), "share_lan without key refused");
    assert_eq!(share.effective_bind_host(), "0.0.0.0");

    let mut z = cfg.clone();
    z.max_in_flight = 0;
    assert!(z.validate().is_err());
    z = cfg.clone();
    z.request_timeout_secs = 0;
    assert!(z.validate().is_err());
    z = cfg.clone();
    z.max_body_bytes = 512;
    assert!(z.validate().is_err());
    z = cfg.clone();
    z.cors_origin = "*".to_string();
    assert!(z.validate().is_err(), "wildcard CORS refused");

    let mut secret = cfg;
    secret.api_key = "topsecretkey123".to_string();
    assert!(
        !format!("{secret:?}").contains("topsecretkey123"),
        "Debug leaked api key"
    );
}

#[test]
fn host_and_cors_allowlists_reject_untrusted_names() {
    let cfg = ServerSettings::default();
    assert!(is_valid_host_header("127.0.0.1:1234", &cfg, 1234));
    assert!(is_valid_host_header("localhost:1234", &cfg, 1234));
    assert!(is_valid_host_header("LOCALHOST:1234", &cfg, 1234));
    assert!(is_valid_host_header("127.0.0.1", &cfg, 1234));
    assert!(is_valid_host_header("192.168.1.20:1234", &cfg, 1234));
    assert!(is_valid_host_header("[::1]:1234", &cfg, 1234));
    for h in [
        "",
        "evil.example",
        "127.0.0.1.evil.com",
        "foo.localhost:1234",
        "evil.local:1234",
        "localhost:9999",
        "evil.com@127.0.0.1",
        "localhost:1234/path",
    ] {
        assert!(
            !is_valid_host_header(h, &cfg, 1234),
            "host {h:?} must be refused"
        );
    }
    let mut trusted = cfg.clone();
    trusted.trusted_hosts = vec!["my-box.lan".to_string()];
    assert!(is_valid_host_header("my-box.lan:1234", &trusted, 1234));
    assert!(!is_valid_host_header("my-box.lan:9999", &trusted, 1234));

    assert!(is_allowed_cors_origin("http://localhost:3000", &cfg));
    assert!(is_allowed_cors_origin("http://127.0.0.1:5173", &cfg));
    assert!(!is_allowed_cors_origin("https://evil.example", &cfg));
    assert!(!is_allowed_cors_origin("null", &cfg));
    assert!(!is_allowed_cors_origin("", &cfg));
    let mut explicit = cfg;
    explicit.cors_origin = "https://app.example".to_string();
    assert!(is_allowed_cors_origin("https://app.example", &explicit));
    assert!(!is_allowed_cors_origin("https://other.example", &explicit));
}

#[test]
fn error_taxonomy_envelopes_and_statuses() {
    let cases = [
        (ServerError::Validation("bad field".to_string()), 400),
        (ServerError::Unauthorized, 401),
        (ServerError::ForbiddenHost, 403),
        (ServerError::NotFound, 404),
        (ServerError::MethodNotAllowed, 405),
        (ServerError::PayloadTooLarge, 413),
        (ServerError::UnsupportedMediaType, 415),
        (ServerError::RateLimited, 429),
        (ServerError::ServerBusy, 503),
        (ServerError::ModelNotLoaded, 503),
        (ServerError::Upstream("engine failed".to_string()), 502),
        (ServerError::Timeout, 504),
    ];
    for (err, status) in cases {
        assert_eq!(err.http_status(), status, "status for {err}");
        let ob: Value = serde_json::from_slice(&err.body_bytes(false)).expect("openai error JSON");
        assert!(
            ob["error"]["message"].as_str().unwrap_or("").len() > 3,
            "message non-empty: {ob}"
        );
        assert_eq!(ob["error"]["code"], err.code());
        assert!(ob["error"]["type"].as_str().is_some());
        let ab: Value =
            serde_json::from_slice(&err.body_bytes(true)).expect("anthropic error JSON");
        assert_eq!(ab["type"], "error");
        assert!(ab["error"]["type"].as_str().is_some());
        assert!(ab["error"]["message"].as_str().is_some());
    }
    assert_eq!(
        ServerError::Validation("x".into()).anthropic_type(),
        "invalid_request_error"
    );
    assert_eq!(ServerError::ModelNotLoaded.http_status(), 503);
    let mb: Value = serde_json::from_slice(&ServerError::ModelNotLoaded.body_bytes(false))
        .unwrap_or(Value::Null);
    assert_eq!(mb["error"]["code"], "model_not_loaded");
}

#[test]
fn openai_parse_completion_and_sse_contracts() {
    let body = json!({
        "model": "test-model",
        "stream": true,
        "messages": [
            {"role": "system", "content": "You are helpful"},
            {"role": "user", "content": "Hi"},
            {"role": "assistant", "content": "Let me read.", "tool_calls": [
                {"id": "call_9", "type": "function", "function": {"name": "read", "arguments": "{\"file_path\":\"a.txt\"}"}}
            ]},
            {"role": "tool", "tool_call_id": "call_9", "content": "file body"}
        ],
        "tools": [{"type": "function", "function": {"name": "read", "description": "Read file", "parameters": {"type": "object", "properties": {"file_path": {"type": "string"}}, "required": ["file_path"]}}}]
    })
    .to_string();
    let parsed = parse_openai_chat(body.as_bytes()).expect("valid openai chat request");
    assert!(parsed.stream);
    assert_eq!(parsed.tools.len(), 1);
    assert_eq!(parsed.tools[0].name, "read");
    assert!(parsed.tools[0].parameters_json.contains("file_path"));
    assert_eq!(parsed.messages[0].role(), Role::System);
    assert!(parsed
        .messages
        .iter()
        .any(|m| m.role() == Role::System && m.content().contains("file body")));
    let turn = parsed
        .messages
        .iter()
        .find(|m| m.role() == Role::Assistant && m.content().starts_with('\u{2692}'))
        .expect("assistant tool turn");
    let (pre, calls) = decode_tool_turn_record(turn.content()).expect("decode tool turn");
    assert_eq!(pre, "Let me read.");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id.as_deref(), Some("call_9"));
    assert_eq!(calls[0].name, "read");

    assert!(parse_openai_chat(b"not json").is_err());
    assert!(parse_openai_chat(br#"{"model":"m","messages":[]}"#).is_err());
    assert!(parse_openai_chat(br#"{"model":"m"}"#).is_err());

    let reply = super::CollectedReply {
        text: "Hello world".to_string(),
        prompt_tokens: 5,
        completion_tokens: 3,
        finish_reason: "stop".to_string(),
        ..Default::default()
    };
    let out: Value = serde_json::from_slice(&build_openai_completion(
        "chatcmpl-1",
        1700000000,
        "test-model",
        &reply,
    ))
    .expect("openai completion JSON");
    assert_eq!(out["object"], "chat.completion");
    assert_eq!(out["model"], "test-model");
    assert_eq!(out["choices"][0]["message"]["content"], "Hello world");
    assert_eq!(out["choices"][0]["finish_reason"], "stop");
    assert_eq!(out["usage"]["prompt_tokens"], 5);
    assert_eq!(out["usage"]["total_tokens"], 8);

    let mut tool_reply = reply.clone();
    tool_reply.calls = vec![(
        "call_1".to_string(),
        "bash".to_string(),
        "{\"command\":\"ls\"}".to_string(),
    )];
    let tout: Value = serde_json::from_slice(&build_openai_completion(
        "chatcmpl-2",
        1700000000,
        "test-model",
        &tool_reply,
    ))
    .expect("openai tool completion");
    assert_eq!(tout["choices"][0]["finish_reason"], "tool_calls");
    assert_eq!(
        tout["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
        "bash"
    );

    let mut sse = openai::OpenAiSseState::new("chatcmpl-3", 1700000000, "test-model");
    let mut frames = sse.on_event(&EngineEvent::Token {
        delta: "Hi".to_string(),
    });
    frames.extend(sse.on_event(&EngineEvent::Usage {
        prompt_tokens: 4,
        completion_tokens: 2,
        reasoning_tokens: 0,
    }));
    frames.extend(sse.finish());
    assert!(frames.iter().any(|f| f.contains("[DONE]")));
    for f in &frames {
        assert!(f.starts_with("data: "), "openai SSE data frame: {f}");
        assert!(f.ends_with("\n\n"), "openai SSE blank line terminator");
    }
    let parsed_frames = parse_frames(&frames);
    assert_eq!(parsed_frames[0]["choices"][0]["delta"]["content"], "Hi");
    assert!(parsed_frames
        .iter()
        .any(|f| f["choices"][0]["finish_reason"] == "stop"
            || f["choices"][0]["finish_reason"].is_string()));
}

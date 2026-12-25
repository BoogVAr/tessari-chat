//! C7 preset contract tests plus Kimi URL normalization and model-list proofs.

use std::collections::BTreeMap;
use std::time::Duration;

use futures::StreamExt;
use serde_json::json;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::{
    cloud_preset, default_cloud_model_id, normalize_kimi_coding_base_url, EngineId, MessageId,
    ProtocolFamily,
};

use super::cloud_http::{
    build_chat_headers_openai, build_fetch_headers, key_check_url, models_urls, CloudTestCategory,
    CloudTimeouts,
};
use super::cloud_models::{fetch_models, test_connection, CloudFetchInput};
use super::cloud_openai::CloudOpenAiEngine;
use super::loopback_testkit::{LoopbackServer, TestReply};

const KEY: &str = "test-key-0001";

fn lookup<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn fetch_input(base: &str, preset_id: &str) -> CloudFetchInput {
    let p = cloud_preset(preset_id).unwrap_or_else(|| panic!("preset {preset_id} exists"));
    CloudFetchInput {
        base_url: base.to_string(),
        api_key: KEY.to_string(),
        preset_id: preset_id.to_string(),
        protocol_family: p.protocol_family,
        supports_model_listing: p.supports_model_listing,
        custom_headers: BTreeMap::new(),
        own_server_ports: Vec::new(),
        timeouts: CloudTimeouts::default(),
    }
}

#[test]
fn kimi_subscription_listing_enabled_default_k32_flash_and_coding_root_normalization() {
    let p = cloud_preset("kimi-subscription").unwrap_or_else(|| panic!("kimi preset"));
    assert!(
        p.supports_model_listing,
        "user directive: Kimi models must be pulled via /models"
    );
    assert_eq!(p.default_base_url, "https://api.kimi.ai/coding/v1");
    assert_eq!(
        default_cloud_model_id("kimi-subscription").as_deref(),
        Some("k3.2-flash")
    );
    assert_eq!(
        normalize_kimi_coding_base_url("https://api.kimi.ai/coding/"),
        "https://api.kimi.ai/coding/v1"
    );
    assert_eq!(
        normalize_kimi_coding_base_url("https://api.kimi.ai/coding"),
        "https://api.kimi.ai/coding/v1"
    );
    assert_eq!(
        normalize_kimi_coding_base_url("https://api.kimi.com/coding/"),
        "https://api.kimi.com/coding/v1"
    );
    let urls = models_urls("https://api.kimi.ai/coding/").unwrap_or_else(|e| panic!("urls: {e}"));
    assert_eq!(urls[0], "https://api.kimi.ai/coding/v1/models");
}

#[test]
fn c7_openrouter_kimi_moonshot_exact_urls_and_auth_headers_from_builders() {
    let or = cloud_preset("openrouter").unwrap_or_else(|| panic!("or"));
    assert_eq!(or.default_base_url, "https://openrouter.ai/api/v1");
    let ou = models_urls(or.default_base_url).unwrap_or_else(|e| panic!("ou: {e}"));
    assert_eq!(ou[0], "https://openrouter.ai/api/v1/models");
    let ok = or
        .key_check
        .unwrap_or_else(|| panic!("openrouter key_check"));
    let kurl = key_check_url(or.default_base_url, &ok).unwrap_or_else(|e| panic!("kurl: {e}"));
    assert_eq!(kurl, "https://openrouter.ai/api/v1/key");
    let oh = build_fetch_headers(or.protocol_family, KEY, &BTreeMap::new());
    assert_eq!(lookup(&oh, "Authorization"), Some("Bearer test-key-0001"));

    let sub = cloud_preset("kimi-subscription").unwrap_or_else(|| panic!("sub"));
    assert_eq!(sub.default_base_url, "https://api.kimi.ai/coding/v1");
    assert_eq!(sub.alt_base_urls, &["https://api.kimi.com/coding/v1"]);
    assert_eq!(sub.protocol_family, ProtocolFamily::OpenaiChatCompletions);
    let sh = build_chat_headers_openai(KEY, &BTreeMap::new());
    assert_eq!(lookup(&sh, "Authorization"), Some("Bearer test-key-0001"));
    assert_eq!(lookup(&sh, "x-api-key"), None);

    let mp = cloud_preset("moonshot").unwrap_or_else(|| panic!("mp"));
    assert_eq!(mp.default_base_url, "https://api.moonshot.ai/v1");
    assert_eq!(mp.alt_base_urls, &["https://api.moonshot.cn/v1"]);
    assert_ne!(sub.default_base_url, mp.default_base_url);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_c7_three_presets_models_fetch_and_chat_hit_distinct_suffixes() {
    let chunk = json!({
        "id": "c1", "object": "chat.completion.chunk", "created": 1, "model": "k3.2-flash",
        "choices": [{"index": 0, "delta": {"content": "KIMI_C7_OK"}, "finish_reason": "stop"}]
    });
    let sse = format!("data: {chunk}\n\ndata: [DONE]\n\n");
    let cases = [
        ("openrouter", "/api/v1"),
        ("kimi-subscription", "/coding/v1"),
        ("moonshot", "/v1"),
    ];
    for (preset_id, expected_suffix) in cases {
        let p = cloud_preset(preset_id).unwrap_or_else(|| panic!("preset {preset_id}"));
        let url = reqwest::Url::parse(p.default_base_url).unwrap_or_else(|e| panic!("parse: {e}"));
        assert_eq!(
            url.path(),
            expected_suffix,
            "preset {preset_id} default URL path suffix"
        );
        let expected_models_path = format!("{expected_suffix}/models");
        let expected_chat_path = format!("{expected_suffix}/chat/completions");
        let models_path_guard = expected_models_path.clone();
        let chat_path_guard = expected_chat_path.clone();
        let sse_reply = sse.clone();
        let srv = LoopbackServer::start(move |req| {
            if req.path == models_path_guard {
                return TestReply::json(
                    200,
                    r#"{"data":[{"id":"k3.2-flash","context_length":1048576},{"id":"k3.1-pro"}]}"#,
                );
            }
            if req.path == chat_path_guard {
                return TestReply::text(200, "text/event-stream", &sse_reply);
            }
            TestReply::json(404, r#"{"error":"wrong path for preset"}"#)
        });

        let loop_base = srv.url(expected_suffix);
        let fetched = fetch_models(&fetch_input(&loop_base, preset_id))
            .await
            .unwrap_or_else(|e| panic!("fetch_models {preset_id}: {e}"));
        assert_eq!(fetched.models[0].id, "k3.2-flash");

        let eng = CloudOpenAiEngine::new(
            EngineId::new("c7-engine"),
            loop_base,
            "k3.2-flash".to_string(),
            KEY.to_string(),
            BTreeMap::new(),
            &[],
        )
        .unwrap_or_else(|e| panic!("engine new {preset_id}: {e}"));
        let m = ChatMessage::new(
            MessageId::new(),
            tessari_chat_types::ChatId::new(),
            Role::User,
            "ping".to_string(),
            std::time::SystemTime::now(),
        )
        .unwrap_or_else(|e| panic!("msg: {e}"));
        let cr = ChatRequest::new(
            tessari_chat_types::ChatId::new(),
            EngineId::new("c7-engine"),
            vec![m],
            "k3.2-flash".to_string(),
        )
        .unwrap_or_else(|e| panic!("req: {e}"));
        let events = tokio::time::timeout(Duration::from_secs(10), async {
            let mut s = eng.stream_chat(cr);
            let mut out = Vec::new();
            while let Some(ev) = s.next().await {
                out.push(ev);
                if out.len() > 50 {
                    break;
                }
            }
            out
        })
        .await
        .unwrap_or_else(|_| panic!("stream timed out for {preset_id}"));
        let saw_token = events
            .iter()
            .any(|e| matches!(e, Ok(EngineEvent::Token { delta: t }) if t == "KIMI_C7_OK"));
        assert!(
            saw_token && events.iter().any(|e| matches!(e, Ok(EngineEvent::Done))),
            "{preset_id} events: {events:?}"
        );

        let snap = srv.snapshot();
        let paths: Vec<&str> = snap.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![expected_models_path.as_str(), expected_chat_path.as_str()],
            "{preset_id} paths"
        );
        for r in &snap {
            let auth = r.header("authorization");
            assert_eq!(
                auth,
                Some("Bearer test-key-0001"),
                "{preset_id} Bearer header"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_kimi_test_connection_lists_models_and_verifies_key() {
    let srv = LoopbackServer::start(|req| {
        assert_eq!(
            req.path, "/coding/v1/models",
            "Kimi Test must hit models listing endpoint"
        );
        assert!(
            req.query.is_empty(),
            "OpenAI model list has no extra query params: {}",
            req.query
        );
        TestReply::json(
            200,
            r#"{"data":[{"id":"k3.2-flash","context_length":1048576}]}"#,
        )
    });
    let base = srv.url("/coding/v1");
    let out = test_connection(&fetch_input(&base, "kimi-subscription"))
        .await
        .unwrap_or_else(|e| panic!("test_connection err: {e}"));
    assert_eq!(
        out.status,
        CloudTestCategory::Verified,
        "Kimi Test verified via model list: {out:?}"
    );
    assert_eq!(out.status_text, "Key verified");
    assert_eq!(srv.count(), 1);
}

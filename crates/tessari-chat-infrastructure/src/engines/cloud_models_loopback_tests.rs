//! Loopback HTTP integration tests for live model fetch and Test connection.

use std::sync::mpsc;
use std::time::Duration;

use super::cloud_http::{CloudFetchError, CloudTestCategory, CloudTimeouts};
use super::cloud_models::{fetch_models, test_connection, CloudFetchInput};
use super::loopback_testkit::{LoopbackServer, TestReply};

const KEY: &str = "test-key-0001";

fn ok_or_panic<T, E: std::fmt::Display>(r: Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("expected Ok, got {e}"),
    }
}

fn input_for(base: &str, preset: &str) -> CloudFetchInput {
    CloudFetchInput::for_preset(preset, base, KEY)
}

fn held_server(rx: mpsc::Receiver<()>) -> LoopbackServer {
    let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(rx)));
    LoopbackServer::start(move |_| match slot.lock().ok().and_then(|mut g| g.take()) {
        Some(r) => TestReply::text(200, "application/json", "{}").held(r),
        None => TestReply::text(200, "application/json", "{}"),
    })
}

fn short_timeouts() -> CloudTimeouts {
    CloudTimeouts {
        fetch: Duration::from_millis(150),
        check: Duration::from_millis(150),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_models_fetch_captures_exact_url_headers_and_parses_data_array() {
    let srv = LoopbackServer::start(|req| {
        assert_eq!(req.method, "GET");
        TestReply::json(
            200,
            r#"{"data":[{"id":"m1","owned_by":"acme","context_length":32768},{"id":"m2","name":"Model Two"}]}"#,
        )
    });
    let mut input = input_for(&srv.base_url, "custom");
    input
        .custom_headers
        .insert("X-Org".to_string(), "org-1".to_string());
    let res = ok_or_panic(fetch_models(&input).await);
    assert_eq!(res.pages_fetched, 1);
    assert!(!res.pagination_truncated);
    assert_eq!(
        res.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        vec!["m1", "m2"]
    );
    assert_eq!(res.models[0].context_length, Some(32768));
    assert_eq!(res.models[0].owned_by.as_deref(), Some("acme"));
    let reqs = srv.snapshot();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].target, "/models");
    assert!(
        reqs[0].body.is_empty(),
        "GET model fetch must send empty body"
    );
    assert_eq!(
        reqs[0].header("authorization"),
        Some("Bearer test-key-0001")
    );
    assert_eq!(reqs[0].header("x-api-key"), Some("test-key-0001"));
    assert_eq!(reqs[0].header("x-org"), Some("org-1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_models_404_triggers_v1_models_fallback_and_non404_does_not() {
    let srv = LoopbackServer::start(|req| {
        if req.path == "/models" {
            TestReply::text(
                404,
                "application/json",
                r#"{"error":{"message":"no route"}}"#,
            )
        } else {
            TestReply::json(200, r#"{"data":[{"id":"from-v1"}]}"#)
        }
    });
    let input = input_for(&srv.base_url, "custom");
    let res = ok_or_panic(fetch_models(&input).await);
    assert_eq!(res.models[0].id, "from-v1");
    let paths: Vec<String> = srv.snapshot().iter().map(|r| r.target.clone()).collect();
    assert_eq!(paths, vec!["/models".to_string(), "/v1/models".to_string()]);

    let srv401 =
        LoopbackServer::start(|_| TestReply::json(401, r#"{"error":{"message":"bad key"}}"#));
    let err401 = fetch_models(&input_for(&srv401.base_url, "custom"))
        .await
        .expect_err("401 must fail");
    assert!(
        matches!(err401, CloudFetchError::InvalidKey { .. }),
        "{err401:?}"
    );
    assert_eq!(srv401.count(), 1, "401 must not trigger fallback");

    let srv_v1 = LoopbackServer::start(|_| TestReply::json(404, r#"{"error":{"message":"nf"}}"#));
    let input_v1 = input_for(&srv_v1.url("/v1"), "custom");
    let _ = fetch_models(&input_v1).await;
    assert_eq!(
        srv_v1.count(),
        1,
        "base already containing /v1 never tries /v1/v1"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_key_check_openrouter_calls_key_endpoint_and_2xx_json_is_verified_but_html_200_unverified(
) {
    let srv = LoopbackServer::start(|req| match req.path.as_str() {
        "/api/v1/key" => TestReply::json(200, r#"{"data":{"label":"test","usage":0}}"#),
        _ => TestReply::json(200, r#"{"data":[{"id":"m"}]}"#),
    });
    let input = input_for(&srv.url("/api/v1"), "openrouter");
    let out = ok_or_panic(test_connection(&input).await);
    assert_eq!(out.status, CloudTestCategory::Verified);
    assert_eq!(out.status_text, "Key verified");
    let reqs = srv.snapshot();
    assert_eq!(
        reqs.len(),
        1,
        "key_check must be one call, not /models fallback"
    );
    assert_eq!(reqs[0].path, "/api/v1/key");
    assert_eq!(
        reqs[0].header("authorization"),
        Some("Bearer test-key-0001")
    );

    let html_srv =
        LoopbackServer::start(|_| TestReply::text(200, "text/html", "<html>captive portal</html>"));
    let html_out =
        ok_or_panic(test_connection(&input_for(&html_srv.url("/api/v1"), "openrouter")).await);
    assert_eq!(html_out.status, CloudTestCategory::Unverified);
    assert!(
        html_out.status_text.starts_with("Not verified:"),
        "{html_out:?}"
    );

    let key401 = LoopbackServer::start(|_| TestReply::json(401, r#"{"error":"bad"}"#));
    let k401_out =
        ok_or_panic(test_connection(&input_for(&key401.url("/api/v1"), "openrouter")).await);
    assert_eq!(k401_out.status, CloudTestCategory::InvalidKey);

    // Non-listing probe branch (supports_model_listing=false override, used by custom endpoints):
    // 2xx Verified, 404 Unverified (never InvalidKey).
    let probe_ok = LoopbackServer::start(|req| {
        assert_eq!(req.target, "/coding/v1/models");
        TestReply::json(200, r#"{"ok":true}"#)
    });
    let mut probe_in = input_for(&probe_ok.url("/coding/v1"), "kimi-subscription");
    probe_in.supports_model_listing = false;
    let po = ok_or_panic(test_connection(&probe_in).await);
    assert_eq!(po.status, CloudTestCategory::Verified);
    assert_eq!(probe_ok.count(), 1);

    let probe_404 =
        LoopbackServer::start(|_| TestReply::json(404, r#"{"error":{"message":"no list"}}"#));
    let mut probe_404_in = input_for(&probe_404.url("/coding/v1"), "kimi-subscription");
    probe_404_in.supports_model_listing = false;
    let p404 = ok_or_panic(test_connection(&probe_404_in).await);
    assert_eq!(p404.status, CloudTestCategory::Unverified);
    assert_eq!(
        p404.status_text,
        "Not verified: model endpoint not found (check Base URL path)"
    );
    assert_eq!(probe_404.count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_test_connection_401_maps_to_invalid_key_and_400_api_key_invalid_maps_to_invalid_key(
) {
    let s401 = LoopbackServer::start(|_| {
        TestReply::json(401, r#"{"error":{"message":"Invalid API key"}}"#)
    });
    let o401 = ok_or_panic(test_connection(&input_for(&s401.base_url, "moonshot")).await);
    assert_eq!(o401.status, CloudTestCategory::InvalidKey);
    assert_eq!(o401.status_text, "Key invalid");

    let s400 = LoopbackServer::start(|_| {
        TestReply::json(
            400,
            r#"{"error":{"code":"API_KEY_INVALID","message":"key bad"}}"#,
        )
    });
    let o400 = ok_or_panic(test_connection(&input_for(&s400.base_url, "moonshot")).await);
    assert_eq!(o400.status, CloudTestCategory::InvalidKey);
    assert_eq!(o400.status_text, "Key invalid");

    let s401_plain = LoopbackServer::start(|_| TestReply::text(401, "text/plain", "unauthorized"));
    let o401p = ok_or_panic(test_connection(&input_for(&s401_plain.base_url, "moonshot")).await);
    assert_eq!(o401p.status, CloudTestCategory::InvalidKey);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_test_connection_missing_permission_401_and_403_and_402_and_429_map_to_distinct_unverified_reasons(
) {
    let cases = [
        (
            401,
            r#"{"error":{"message":"missing scopes: models:read","code":"insufficient_permissions"}}"#,
            "Not verified: key lacks model-list permission (check scopes or try chat)",
        ),
        (
            403,
            r#"{"error":{"message":"budget limit exceeded"}}"#,
            "Not verified: access forbidden (check key permissions, budget limits or region)",
        ),
        (
            402,
            r#"{"error":{"message":"insufficient credits"}}"#,
            "Not verified: account credit limit reached (check provider billing balance)",
        ),
        (
            429,
            r#"{"error":{"message":"too many requests"}}"#,
            "Not verified: provider rate limit hit (retry in a moment)",
        ),
        (
            503,
            r#"{"error":{"message":"down"}}"#,
            "Not verified: provider server error (retry shortly)",
        ),
    ];
    let mut texts = Vec::new();
    for (status, body, expected_text) in cases {
        let srv = LoopbackServer::start(move |_| TestReply::json(status, body));
        let out = ok_or_panic(test_connection(&input_for(&srv.base_url, "moonshot")).await);
        assert_eq!(
            out.status,
            CloudTestCategory::Unverified,
            "status {status} must never be InvalidKey"
        );
        assert_eq!(out.status_text, expected_text, "status {status}");
        assert!(!texts.contains(&out.status_text));
        texts.push(out.status_text);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_cross_origin_302_redirect_is_not_followed_and_server_b_receives_zero_requests() {
    let b = LoopbackServer::start(|_| TestReply::json(200, r#"{"data":[{"id":"leaked"}]}"#));
    let loc = b.url("/models");
    let a = LoopbackServer::start(move |_| TestReply::redirect(302, &loc));
    let mut input = input_for(&a.base_url, "custom");
    input
        .custom_headers
        .insert("X-Custom-Secret".to_string(), KEY.to_string());

    let fres = fetch_models(&input).await;
    let b_count_fetch = b.count();
    assert_eq!(
        b_count_fetch, 0,
        "server B must receive 0 requests on fetch redirect, got {b_count_fetch}"
    );
    let ferr = fres.expect_err("fetch redirect must be refused");
    assert_eq!(ferr, CloudFetchError::RedirectRefused { status: 302 });
    assert_eq!(ferr.category(), "redirect_refused");
    let tout = ok_or_panic(test_connection(&input).await);
    assert_eq!(tout.status, CloudTestCategory::Unverified);
    assert_eq!(
        tout.status_text,
        "Not verified: endpoint redirected - set Base URL to the final https:// address"
    );
    assert_eq!(a.count(), 2, "one fetch + one test hit server A");
    assert_eq!(
        b.count(),
        0,
        "server B must receive 0 requests after test too"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_401_body_echoing_test_key_0001_is_redacted_in_error_display_and_debug() {
    let srv = LoopbackServer::start(|_| {
        TestReply::json(401, &format!("{{\"error\":\"bad key {KEY} echoed\"}}"))
    });
    let err = fetch_models(&input_for(&srv.base_url, "custom"))
        .await
        .expect_err("401 fails");
    assert!(matches!(err, CloudFetchError::InvalidKey { .. }), "{err:?}");
    assert!(!format!("{err}").contains(KEY), "key in Display: {err}");
    assert!(!format!("{err:?}").contains(KEY), "key in Debug: {err:?}");

    let out = ok_or_panic(test_connection(&input_for(&srv.base_url, "custom")).await);
    assert!(!out.detail.contains(KEY));
    assert!(!out.status_text.contains(KEY));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_timeout_malformed_json_and_2xx_error_envelope_are_typed_errors_with_redacted_text(
) {
    let (tx, rx) = mpsc::channel();
    let held = held_server(rx);
    let mut input = input_for(&held.base_url, "custom");
    input.timeouts = short_timeouts();
    let terr = fetch_models(&input)
        .await
        .expect_err("held server must time out");
    assert_eq!(terr, CloudFetchError::Timeout);
    let _ = tx.send(());

    let (tx2, rx2) = mpsc::channel();
    let held2 = held_server(rx2);
    let mut tinput = input_for(&held2.base_url, "custom");
    tinput.timeouts = short_timeouts();
    let tout = ok_or_panic(test_connection(&tinput).await);
    let _ = tx2.send(());
    assert_eq!(tout.status, CloudTestCategory::Unverified);
    assert_eq!(
        tout.status_text,
        "Not verified: request timed out (check network and Base URL host)"
    );

    let bad_json =
        LoopbackServer::start(|_| TestReply::text(200, "application/json", "not-json {"));
    let merr = fetch_models(&input_for(&bad_json.base_url, "custom"))
        .await
        .expect_err("bad json fails");
    assert!(
        matches!(merr, CloudFetchError::Malformed { .. }),
        "{merr:?}"
    );
    let mout = ok_or_panic(test_connection(&input_for(&bad_json.base_url, "custom")).await);
    assert_eq!(
        mout.status_text,
        "Not verified: unexpected response format from provider"
    );

    let env = LoopbackServer::start(|_| {
        TestReply::json(
            200,
            &format!("{{\"error\":{{\"message\":\"denied {KEY}\"}}}}"),
        )
    });
    let eerr = fetch_models(&input_for(&env.base_url, "custom"))
        .await
        .expect_err("envelope fails");
    assert!(
        matches!(eerr, CloudFetchError::UpstreamEnvelope { .. }),
        "{eerr:?}"
    );
    assert!(!format!("{eerr}").contains(KEY));

    let dead = LoopbackServer::start(|_| TestReply::text(200, "application/json", "{}"));
    let dead_url = dead.base_url.clone();
    drop(dead);
    let uerr = fetch_models(&input_for(&dead_url, "custom"))
        .await
        .expect_err("closed port unreachable");
    assert!(
        matches!(uerr, CloudFetchError::Unreachable { .. }),
        "{uerr:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_anthropic_pagination_follows_after_id_up_to_five_pages_with_cycle_guard_and_loss_accounting(
) {
    let normal = LoopbackServer::start(|req| match req.target.as_str() {
        "/v1/models?limit=100" => TestReply::json(
            200,
            r#"{"data":[{"id":"a"}],"has_more":true,"last_id":"A/B"}"#,
        ),
        "/v1/models?limit=100&after_id=A%2FB" => TestReply::json(
            200,
            r#"{"data":[{"id":"b"},{"id":"a"}],"has_more":true,"last_id":"cur2"}"#,
        ),
        "/v1/models?limit=100&after_id=cur2" => {
            TestReply::json(200, r#"{"data":[{"id":"c"}],"has_more":false}"#)
        }
        _ => TestReply::text(400, "text/plain", "unexpected cursor URL"),
    });
    let nres = ok_or_panic(fetch_models(&input_for(&normal.url("/v1"), "anthropic")).await);
    assert_eq!(nres.pages_fetched, 3);
    assert!(!nres.pagination_truncated);
    assert_eq!(
        nres.models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        vec!["a", "b", "c"]
    );
    assert_eq!(normal.count(), 3);

    // Exact 2-page cursor cycle: page1 last_id=A, page2 after_id=A last_id=A has_more=true.
    let cycle = LoopbackServer::start(|_| {
        TestReply::json(
            200,
            r#"{"data":[{"id":"m1"}],"has_more":true,"last_id":"A"}"#,
        )
    });
    let cres = ok_or_panic(fetch_models(&input_for(&cycle.url("/v1"), "anthropic")).await);
    assert_eq!(
        cycle.count(),
        2,
        "cycle guard must stop at 2 requests, not page cap"
    );
    assert_eq!(cres.pages_fetched, 2);
    assert_eq!(cres.models.len(), 1);
    assert!(!cres.pagination_truncated);

    // Endless distinct pages -> stops at 5 with loss accounting truncated=true.
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c2 = std::sync::Arc::clone(&counter);
    let endless = LoopbackServer::start(move |req| {
        let n = c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let expected_q = if n == 0 {
            "limit=100".to_string()
        } else {
            format!("limit=100&after_id=cur-{}", n - 1)
        };
        assert_eq!(req.query, expected_q);
        let body =
            format!("{{\"data\":[{{\"id\":\"p{n}\"}}],\"has_more\":true,\"last_id\":\"cur-{n}\"}}");
        TestReply::json(200, &body)
    });
    let eres = ok_or_panic(fetch_models(&input_for(&endless.url("/v1"), "anthropic")).await);
    assert_eq!(eres.pages_fetched, 5);
    assert!(eres.pagination_truncated);
    assert_eq!(eres.models.len(), 5, "all 5 distinct page models retained");
    assert_eq!(endless.count(), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_anthropic_chat_base_v1_models_url_resolves_to_v1_models() {
    let srv = LoopbackServer::start(|req| {
        assert_eq!(req.target, "/v1/models?limit=100");
        assert_eq!(req.header("x-api-key"), Some(KEY));
        assert_eq!(req.header("anthropic-version"), Some("2023-06-01"));
        TestReply::json(
            200,
            r#"{"data":[{"id":"claude-test","display_name":"Claude Test"}],"has_more":false}"#,
        )
    });
    let res = ok_or_panic(fetch_models(&input_for(&srv.url("/v1"), "anthropic")).await);
    assert_eq!(res.models.len(), 1);
    assert_eq!(res.models[0].label, "Claude Test");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_openai_family_pagination_single_request_only() {
    let srv = LoopbackServer::start(|_| {
        TestReply::json(
            200,
            r#"{"data":[{"id":"only-1"}],"has_more":true,"last_id":"next-cursor"}"#,
        )
    });
    let res = ok_or_panic(fetch_models(&input_for(&srv.base_url, "openrouter")).await);
    assert_eq!(res.models.len(), 1);
    assert_eq!(res.pages_fetched, 1);
    assert!(!res.pagination_truncated);
    assert_eq!(srv.count(), 1, "OpenAI family must never paginate");
}

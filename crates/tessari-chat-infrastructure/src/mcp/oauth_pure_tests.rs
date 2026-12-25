//! Pure OAuth security predicate tests (`iss` 4-row table, PKCE S256, URL allowlist, registration order).

use super::error::McpError;
use super::oauth_types::{
    as_metadata_urls, choose_client_registration, is_allowed_oauth_url, pkce_s256_supported,
    prm_well_known_urls, validate_iss_response, ClientRegistrationChoice,
};

#[test]
fn oauth_url_allowlist_https_and_loopback_only_refuses_plain_external_and_userinfo() {
    assert!(is_allowed_oauth_url("https://auth.example.com/mcp", false));
    assert!(is_allowed_oauth_url("http://127.0.0.1:43210/mcp", true));
    assert!(is_allowed_oauth_url("http://localhost:43210/mcp", true));
    assert!(!is_allowed_oauth_url("http://127.0.0.1:43210/mcp", false));
    assert!(
        !is_allowed_oauth_url("http://evil.example.com/mcp", true),
        "non-loopback http refused even if loopback flag set"
    );
    assert!(
        !is_allowed_oauth_url("http://169.254.169.254/latest", true),
        "link-local metadata service not loopback"
    );
    assert!(
        !is_allowed_oauth_url("https://user:pass@auth.example.com/mcp", true),
        "userinfo refused"
    );
    assert!(!is_allowed_oauth_url("file:///etc/passwd", true));
    assert!(!is_allowed_oauth_url("not-a-url", true));
}

#[test]
fn oauth_iss_four_row_table_exact_no_case_or_port_or_slash_folding() {
    let expected = "https://auth.example.com/tenant1";
    // Row 1: supported=true + present match -> accept; mismatch -> reject
    assert!(validate_iss_response(Some(true), Some(expected), expected).is_ok());
    assert!(validate_iss_response(
        Some(true),
        Some("https://evil.example.com/tenant1"),
        expected
    )
    .is_err());
    // Row 2: supported=true + absent -> reject
    assert!(validate_iss_response(Some(true), None, expected).is_err());
    // Row 3: supported=false/absent + present -> compare simple string exact (mismatch reject, match accept)
    for flag in [Some(false), None] {
        assert!(validate_iss_response(flag, Some(expected), expected).is_ok());
        assert!(validate_iss_response(flag, Some("https://evil.example.com"), expected).is_err());
    }
    // Row 4: supported=false/absent + absent -> proceed
    assert!(validate_iss_response(Some(false), None, expected).is_ok());
    assert!(validate_iss_response(None, None, expected).is_ok());

    // RFC 3986 simple string comparison: NO scheme/host case folding, default-port or trailing-slash normalization
    assert!(validate_iss_response(
        Some(true),
        Some("HTTPS://auth.example.com/tenant1"),
        expected
    )
    .is_err());
    assert!(validate_iss_response(
        Some(true),
        Some("https://AUTH.example.com/tenant1"),
        expected
    )
    .is_err());
    assert!(validate_iss_response(
        Some(true),
        Some("https://auth.example.com:443/tenant1"),
        expected
    )
    .is_err());
    assert!(validate_iss_response(
        Some(true),
        Some("https://auth.example.com/tenant1/"),
        expected
    )
    .is_err());

    // Refusal error never carries attacker issuer string
    let err = validate_iss_response(
        Some(true),
        Some("https://evil.example/secret-issuer-token-abc"),
        expected,
    )
    .unwrap_err();
    assert!(!err.to_string().contains("secret-issuer-token-abc"));
    assert!(matches!(err, McpError::OAuth { .. }));
}

#[test]
fn pkce_refused_when_s256_not_advertised_pure() {
    assert!(pkce_s256_supported(Some(&["S256".to_string()][..])));
    assert!(pkce_s256_supported(Some(
        &["plain".to_string(), "S256".to_string()][..]
    )));
    assert!(!pkce_s256_supported(Some(&["plain".to_string()][..])));
    assert!(!pkce_s256_supported(Some(&[][..])));
    assert!(!pkce_s256_supported(None));
}

#[test]
fn registration_priority_four_rows_pure() {
    // 1) user client_id wins even when CIMD and DCR available
    assert_eq!(
        choose_client_registration(
            Some("user-cid-1"),
            Some("https://app.example.com/cimd.json"),
            true,
            Some("https://as.example.com/register")
        ),
        ClientRegistrationChoice::UserClientId
    );
    assert_eq!(
        choose_client_registration(Some("   "), None, false, None),
        ClientRegistrationChoice::NeedsManualClientId,
        "whitespace-only client_id treated as empty"
    );
    // 2) CIMD requires valid https URL AND server cimd_supported == true
    assert_eq!(
        choose_client_registration(
            None,
            Some("https://app.example.com/cimd.json"),
            true,
            Some("https://as.example.com/register")
        ),
        ClientRegistrationChoice::Cimd {
            client_id_url: "https://app.example.com/cimd.json".to_string()
        }
    );
    assert_eq!(
        choose_client_registration(
            None,
            Some("http://127.0.0.1/cimd.json"),
            true,
            Some("https://as.example.com/register")
        ),
        ClientRegistrationChoice::DynamicRegistration,
        "non-https CIMD URL never chosen; falls through to DCR"
    );
    assert_eq!(
        choose_client_registration(
            None,
            Some("https://app.example.com/cimd.json"),
            false,
            Some("https://as.example.com/register")
        ),
        ClientRegistrationChoice::DynamicRegistration,
        "CIMD not advertised by AS falls through to DCR"
    );
    // 3) DCR
    assert_eq!(
        choose_client_registration(None, None, false, Some("https://as.example.com/register")),
        ClientRegistrationChoice::DynamicRegistration
    );
    // 4) manual
    assert_eq!(
        choose_client_registration(None, None, false, None),
        ClientRegistrationChoice::NeedsManualClientId
    );
}

#[test]
fn as_and_prm_well_known_url_orders_exact() {
    let urls = as_metadata_urls("https://auth.example.com/tenant1");
    assert_eq!(
        urls,
        vec![
            "https://auth.example.com/.well-known/oauth-authorization-server/tenant1".to_string(),
            "https://auth.example.com/.well-known/openid-configuration/tenant1".to_string(),
            "https://auth.example.com/tenant1/.well-known/openid-configuration".to_string(),
        ]
    );
    let root_urls = as_metadata_urls("https://auth.example.com");
    assert_eq!(
        root_urls,
        vec![
            "https://auth.example.com/.well-known/oauth-authorization-server".to_string(),
            "https://auth.example.com/.well-known/openid-configuration".to_string(),
        ]
    );
    let prm = prm_well_known_urls("http://127.0.0.1:8080/mcp/sub");
    assert_eq!(
        prm,
        vec![
            "http://127.0.0.1:8080/.well-known/oauth-protected-resource/mcp/sub".to_string(),
            "http://127.0.0.1:8080/.well-known/oauth-protected-resource".to_string(),
        ]
    );
    let prm_root = prm_well_known_urls("http://127.0.0.1:8080/");
    assert_eq!(
        prm_root,
        vec!["http://127.0.0.1:8080/.well-known/oauth-protected-resource".to_string()]
    );
}

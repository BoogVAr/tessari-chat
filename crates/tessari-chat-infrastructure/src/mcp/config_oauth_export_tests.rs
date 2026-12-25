//! Tests for MCP OAuth field mappings, JSON export round-trip and template expansion.

use std::collections::BTreeMap;

use tessari_chat_types::{McpAuthMode, McpServerDraft, McpTransport};

use super::config::{
    expand_string_template, export_mcp_json, is_blocked_host_env, parse_mcp_json, McpConfigError,
};

fn ok_parse(input: &str, single_name: Option<&str>) -> Vec<McpServerDraft> {
    match parse_mcp_json(input, single_name) {
        Ok(p) => p.servers,
        Err(e) => panic!("expected successful parse, got error: {e}"),
    }
}

fn err_parse(input: &str, single_name: Option<&str>) -> McpConfigError {
    match parse_mcp_json(input, single_name) {
        Err(e) => e,
        Ok(p) => panic!(
            "expected parse error, got Ok with {} servers",
            p.servers.len()
        ),
    }
}

#[test]
fn mcp_config_oauth_mappings_camel_snake_false_and_flat() {
    let doc = r#"{
        "mcpServers": {
            "camel": {
                "url": "https://camel.example/mcp",
                "oauth": {
                    "clientId": "camel-client",
                    "clientSecret": "camel-secret",
                    "scope": "mcp:read",
                    "callbackPort": 19877,
                    "redirectUri": "http://127.0.0.1:19877/cb",
                    "client_metadata_url": "https://meta.example/cimd.json",
                    "auth_server_metadata_url": "https://as.example/.well-known/oauth-authorization-server"
                }
            },
            "snake": {
                "type": "http",
                "url": "https://snake.example/mcp",
                "oauth": {
                    "client_id": "snake-client",
                    "client_secret": "snake-secret",
                    "scope": "s2",
                    "callback_port": 23456,
                    "redirect_uri": "http://127.0.0.1:23456/redir",
                    "client_metadata_url": "https://meta2.example/doc.json"
                }
            },
            "noauth": {
                "type": "http",
                "url": "https://noauth.example/mcp",
                "headers": {"Authorization": "Bearer static-tok"},
                "oauth": false
            },
            "vsflat": {
                "type": "http",
                "url": "https://vs.example/mcp",
                "oauthClientId": "vs-oauth-client-id"
            }
        }
    }"#;
    let list = ok_parse(doc, None);
    assert_eq!(list.len(), 4);
    let camel = &list[0];
    assert_eq!(camel.auth_mode, McpAuthMode::OAuth);
    assert_eq!(
        camel.oauth_config.client_id.as_deref(),
        Some("camel-client")
    );
    assert_eq!(
        camel.oauth_config.client_secret.as_deref(),
        Some("camel-secret")
    );
    assert_eq!(camel.oauth_config.scope.as_deref(), Some("mcp:read"));
    assert_eq!(camel.oauth_config.callback_port, Some(19877));
    assert_eq!(
        camel.oauth_config.redirect_uri.as_deref(),
        Some("http://127.0.0.1:19877/cb")
    );
    assert_eq!(
        camel.oauth_config.client_metadata_url.as_deref(),
        Some("https://meta.example/cimd.json")
    );
    assert_eq!(
        camel.oauth_config.auth_server_metadata_url.as_deref(),
        Some("https://as.example/.well-known/oauth-authorization-server")
    );

    let snake = list
        .iter()
        .find(|s| s.name == "snake")
        .unwrap_or_else(|| panic!("snake present"));
    assert_eq!(
        snake.oauth_config.client_id.as_deref(),
        Some("snake-client")
    );
    assert_eq!(snake.oauth_config.callback_port, Some(23456));
    assert_eq!(
        snake.oauth_config.client_metadata_url.as_deref(),
        Some("https://meta2.example/doc.json")
    );
    assert_eq!(
        snake.oauth_config.auth_server_metadata_url, None,
        "fields kept separate"
    );
    let _ = camel;

    let noauth = list
        .iter()
        .find(|s| s.name == "noauth")
        .unwrap_or_else(|| panic!("noauth"));
    assert_eq!(
        noauth.auth_mode,
        McpAuthMode::None,
        "oauth:false disables OAuth"
    );
    assert_eq!(
        noauth.headers.get("Authorization").map(String::as_str),
        Some("Bearer static-tok"),
        "static header kept"
    );

    let flat = list
        .iter()
        .find(|s| s.name == "vsflat")
        .unwrap_or_else(|| panic!("flat"));
    assert_eq!(
        flat.oauth_config.client_id.as_deref(),
        Some("vs-oauth-client-id")
    );

    // Invalid port 0 or 70000 rejected with field path.
    let bad_port = err_parse(
        r#"{"mcpServers": {"p": {"url": "https://p.example/mcp", "oauth": {"callback_port": 0}}}}"#,
        None,
    );
    assert!(
        matches!(bad_port, McpConfigError::Field { ref field, .. } if field.contains("callback")),
        "{bad_port}"
    );
    let bad_port2 = err_parse(
        r#"{"mcpServers": {"p": {"url": "https://p.example/mcp", "oauth": {"callbackPort": 70000}}}}"#,
        None,
    );
    assert!(
        matches!(bad_port2, McpConfigError::Field { ref field, .. } if field.contains("callback")),
        "{bad_port2}"
    );
}

#[test]
fn mcp_config_export_round_trip_preserves_values_and_never_tokens_or_masks() {
    let mut d1 = McpServerDraft {
        name: "alpha".to_string(),
        transport: McpTransport::Stdio,
        command: Some("node".to_string()),
        args: vec!["srv.js".to_string(), "--flag".to_string()],
        cwd: Some("/tmp/ws".to_string()),
        env: BTreeMap::from([("API_KEY".to_string(), "real-env-secret-value".to_string())]),
        enabled: true,
        auth_mode: McpAuthMode::None,
        protocol: "auto".to_string(),
        timeout_ms: Some(30000),
        ..McpServerDraft::default()
    };
    d1.headers = BTreeMap::from([("X-Custom".to_string(), "header-val".to_string())]);

    let mut d2 = McpServerDraft {
        name: "beta-remote".to_string(),
        transport: McpTransport::Http,
        url: Some("https://remote.example/mcp".to_string()),
        headers: BTreeMap::from([(
            "Authorization".to_string(),
            "Bearer export-secret".to_string(),
        )]),
        enabled: true,
        auth_mode: McpAuthMode::OAuth,
        protocol: "2026-07-28".to_string(),
        ..McpServerDraft::default()
    };
    d2.oauth_config = OAuthClientConfigBuilder::build();

    let mut expected = vec![d1.clone(), d2.clone()];
    expected.sort_by(|a, b| a.name.cmp(&b.name));

    let exported = match export_mcp_json(&expected) {
        Ok(s) => s,
        Err(e) => panic!("export failed: {e}"),
    };
    assert!(
        exported.contains("\"mcpServers\""),
        "canonical root key: {exported}"
    );
    assert!(
        !exported.contains("****"),
        "export must use real values never masks"
    );
    assert!(
        !exported.contains("access_token") && !exported.contains("refresh_token"),
        "OAuth tokens never exported"
    );
    assert!(
        !exported.contains("mcp-access-token-777"),
        "token literal not present"
    );

    // Secret values are preserved in explicit export and round-trip back identically.
    assert!(
        exported.contains("real-env-secret-value"),
        "export carries real env values"
    );
    let parsed_back = ok_parse(&exported, None);
    assert_eq!(
        parsed_back, expected,
        "round-trip must equal exported drafts exactly"
    );
}

struct OAuthClientConfigBuilder;
impl OAuthClientConfigBuilder {
    fn build() -> tessari_chat_types::OAuthClientConfig {
        tessari_chat_types::OAuthClientConfig {
            client_id: Some("rt-client-id".to_string()),
            client_secret: Some("rt-client-secret".to_string()),
            scope: Some("scope.a scope.b".to_string()),
            callback_port: Some(31000),
            redirect_uri: Some("http://127.0.0.1:31000/oauth".to_string()),
            client_metadata_url: None,
            auth_server_metadata_url: None,
        }
    }
}

#[test]
fn mcp_config_template_expansion_and_credential_blocklist() {
    let lookup = |k: &str| -> Option<String> {
        match k {
            "MY_VAR" => Some("resolved-value".to_string()),
            "OPENAI_API_KEY" => Some("sk-host-openai-secret".to_string()),
            "ANTHROPIC_API_KEY" => Some("sk-ant-secret".to_string()),
            "TESSARI_AM_TOKEN" => Some("am-secret-token".to_string()),
            "HTTPS_PROXY" => Some("http://proxy.internal:8080".to_string()),
            _ => None,
        }
    };

    // Normal stdio env expansion (apply_blocklist=false): expands set var and default, unset -> "".
    assert_eq!(
        expand_string_template("prefix-${MY_VAR}-suffix", &lookup, false),
        "prefix-resolved-value-suffix"
    );
    assert_eq!(
        expand_string_template("${UNSET_VAR:-fallback}", &lookup, false),
        "fallback"
    );
    assert_eq!(expand_string_template("${UNSET_VAR}", &lookup, false), "");
    assert_eq!(
        expand_string_template("${MY_VAR:-fallback}", &lookup, false),
        "resolved-value",
        "set var wins over default"
    );

    // Multiple occurrences and adjacent templates.
    assert_eq!(
        expand_string_template("${MY_VAR}:${MY_VAR}", &lookup, false),
        "resolved-value:resolved-value"
    );

    // Remote blocklist arm (apply_blocklist=true): blocked host creds read as empty AND ignore default.
    assert_eq!(
        expand_string_template("Bearer ${OPENAI_API_KEY}", &lookup, true),
        "Bearer "
    );
    assert_eq!(
        expand_string_template(
            "https://h/${OPENAI_API_KEY:-should-not-be-used}",
            &lookup,
            true
        ),
        "https://h/",
        "blocklisted credential ignores :-default"
    );
    assert_eq!(
        expand_string_template(
            "${ANTHROPIC_API_KEY}|${TESSARI_AM_TOKEN}|${HTTPS_PROXY}",
            &lookup,
            true
        ),
        "||"
    );
    // Non-blocklisted var in remote still expands.
    assert_eq!(
        expand_string_template("Bearer ${MY_VAR}", &lookup, true),
        "Bearer resolved-value"
    );
    // Plain literal without template untouched; literal dollar not followed by { untouched.
    assert_eq!(
        expand_string_template("$HOME/path", &lookup, true),
        "$HOME/path"
    );
    assert_eq!(
        expand_string_template("cost is $5 {braces}", &lookup, true),
        "cost is $5 {braces}"
    );

    assert!(is_blocked_host_env("OPENAI_API_KEY"));
    assert!(is_blocked_host_env("AWS_SECRET_ACCESS_KEY"));
    assert!(!is_blocked_host_env("MY_VAR"));
    assert!(
        !is_blocked_host_env("openai_api_key"),
        "blocklist names are exact case env names"
    );
}

#[test]
fn mcp_config_round_trip_variations_with_control_arm() {
    for proto in ["auto", "legacy", "2026-07-28"] {
        for timeout in [None, Some(1), Some(120_000)] {
            let d = McpServerDraft {
                name: format!("srv-{proto}-{timeout:?}"),
                transport: McpTransport::Http,
                url: Some(format!("https://example.com/mcp?mode={proto}")),
                headers: BTreeMap::from([("X-Mode".to_string(), proto.to_string())]),
                enabled: timeout.is_some(),
                protocol: proto.to_string(),
                timeout_ms: timeout,
                ..McpServerDraft::default()
            };
            let exp = match export_mcp_json(std::slice::from_ref(&d)) {
                Ok(s) => s,
                Err(e) => panic!("export failed: {e}"),
            };
            let back = ok_parse(&exp, None);
            assert_eq!(
                back,
                vec![d.clone()],
                "round-trip exact for {proto}/{timeout:?}"
            );
            // Control arm: perturb one field and verify round-trip equality check FAILS to match.
            let mut perturbed = d.clone();
            perturbed.enabled = !d.enabled;
            let pert_back = ok_parse(
                &export_mcp_json(std::slice::from_ref(&perturbed)).unwrap_or_default(),
                None,
            );
            assert_ne!(
                pert_back,
                vec![d.clone()],
                "control arm proves perturbation changed value"
            );
        }
    }
}

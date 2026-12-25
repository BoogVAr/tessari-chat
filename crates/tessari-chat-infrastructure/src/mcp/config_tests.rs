//! Tests for pure MCP JSON config import/export and template expansion.

use serde_json::{json, Value};
use tessari_chat_types::{McpServerDraft, McpTransport};

use super::config::{parse_mcp_json, McpConfigError, MAX_JSON_IMPORT_BYTES};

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
fn mcp_config_roots_mcp_servers_and_single_object() {
    let text = r#"{
        "mcpServers": {
            "fs": {
                "type": "stdio",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                "env": {"ROOT_DIR": "/tmp"}
            },
            "remote": {
                "type": "http",
                "url": "https://mcp.example.com/mcp",
                "headers": {"Authorization": "Bearer my-token-123"}
            }
        }
    }"#;
    let servers = ok_parse(text, None);
    assert_eq!(servers.len(), 2);
    assert_eq!(servers[0].name, "fs");
    assert_eq!(servers[0].transport, McpTransport::Stdio);
    assert_eq!(servers[0].command.as_deref(), Some("npx"));
    assert_eq!(servers[0].args[0], "-y");
    assert!(!servers[0].enabled, "enabled defaults to false on import");
    assert_eq!(
        servers[0].env.get("ROOT_DIR").map(String::as_str),
        Some("/tmp")
    );
    assert_eq!(servers[0].protocol, "auto");

    assert_eq!(servers[1].name, "remote");
    assert_eq!(servers[1].transport, McpTransport::Http);
    assert_eq!(
        servers[1].url.as_deref(),
        Some("https://mcp.example.com/mcp")
    );
    assert_eq!(
        servers[1].headers.get("Authorization").map(String::as_str),
        Some("Bearer my-token-123")
    );
    assert!(servers[1].command.is_none());

    // Single server object with explicit name (stdio type inferred from command).
    let single = r#"{"command": "node", "args": ["server.js"], "env": {"PORT": 8080}}"#;
    let one = ok_parse(single, Some("  my-local  "));
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].name, "my-local");
    assert_eq!(one[0].transport, McpTransport::Stdio);
    assert_eq!(one[0].command.as_deref(), Some("node"));
    assert_eq!(
        one[0].env.get("PORT").map(String::as_str),
        Some("8080"),
        "number env value converted to string"
    );

    // Single server object URL only infers http.
    let http_single = ok_parse(r#"{"url": "http://127.0.0.1:9000/mcp"}"#, Some("loop"));
    assert_eq!(http_single[0].transport, McpTransport::Http);

    // Single server without single_name is a named error.
    let err = err_parse(single, None);
    assert!(
        matches!(err, McpConfigError::Field { ref field, .. } if field.contains("name") || field.contains("mcp")),
        "{err}"
    );
}

#[test]
fn mcp_config_roots_vscode_servers_and_opencode_v1_v2() {
    // VS Code editor format uses top-level "servers" and string/number env values.
    let vs = r#"{
        "inputs": [{"id": "api-key", "type": "promptString", "password": true}],
        "servers": {
            "vscode-srv": {
                "type": "stdio",
                "command": "npx",
                "args": ["pkg"],
                "env": {"COUNT": 3}
            },
            "vscode-http": {
                "type": "http",
                "url": "https://example.org/mcp"
            }
        }
    }"#;
    let vs_parsed = ok_parse(vs, None);
    assert_eq!(
        vs_parsed.len(),
        2,
        "inputs array ignored, servers extracted"
    );
    let vs_names: Vec<&str> = vs_parsed.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(vs_names, vec!["vscode-http", "vscode-srv"]);
    let vs_srv = vs_parsed
        .iter()
        .find(|s| s.name == "vscode-srv")
        .unwrap_or_else(|| panic!("vscode-srv present"));
    assert_eq!(vs_srv.env.get("COUNT").map(String::as_str), Some("3"));

    // OpenCode v1: mcp direct map with type local/remote and environment + enabled/timeout.
    let oc_v1 = r#"{
        "mcp": {
            "local-node": {
                "type": "local",
                "command": ["npx", "-y", "some-mcp"],
                "environment": {"FOO": "bar"},
                "enabled": true,
                "timeout": 25000
            },
            "rem": {
                "type": "remote",
                "url": "https://mcp.op.example/v1",
                "headers": {"X-Api-Key": "k123"},
                "disabled": true
            }
        }
    }"#;
    let v1 = ok_parse(oc_v1, None);
    assert_eq!(v1.len(), 2);
    assert_eq!(v1[0].transport, McpTransport::Stdio);
    assert_eq!(v1[0].command.as_deref(), Some("npx"));
    assert_eq!(
        v1[0].args,
        vec!["-y".to_string(), "some-mcp".to_string()],
        "command array tail prepended to args"
    );
    assert_eq!(
        v1[0].env.get("FOO").map(String::as_str),
        Some("bar"),
        "environment mapped to env"
    );
    assert!(v1[0].enabled);
    assert_eq!(v1[0].timeout_ms, Some(25000));
    assert!(!v1[1].enabled, "disabled:true -> enabled false");
    assert_eq!(v1[1].transport, McpTransport::Http);

    // OpenCode v2: mcp.servers + TimeoutConfig {startup, catalog, execution} + disabled + protocol.
    let oc_v2 = r#"{
        "mcp": {
            "timeout": {"startup": 8000, "catalog": 9000, "execution": 45000},
            "servers": {
                "v2local": {
                    "type": "local",
                    "command": ["node", "mcp.js"],
                    "environment": {"A": "1"},
                    "disabled": true,
                    "protocol": "2026-07-28",
                    "codemode": true
                },
                "v2remote": {
                    "type": "remote",
                    "url": "https://mcp.v2.example/mcp",
                    "protocol": "legacy"
                }
            }
        }
    }"#;
    let v2 = ok_parse(oc_v2, None);
    assert_eq!(v2.len(), 2);
    assert_eq!(v2[0].name, "v2local");
    assert!(!v2[0].enabled, "v2 disabled true -> enabled false");
    assert_eq!(v2[0].protocol, "2026-07-28");
    assert_eq!(v2[1].protocol, "legacy");
    assert_eq!(
        v2[1].timeout_ms,
        Some(45000),
        "v2 timeout.execution mapped when server timeout absent"
    );

    // Disambiguation: mcp is a server entry itself (has type/command), NOT a wrapper with servers map.
    let single_in_mcp = ok_parse(
        r#"{"mcp": {"type": "local", "command": ["python3", "srv.py"]}}"#,
        Some("inside-mcp"),
    );
    assert_eq!(single_in_mcp.len(), 1);
    assert_eq!(single_in_mcp[0].name, "inside-mcp");
    assert_eq!(single_in_mcp[0].command.as_deref(), Some("python3"));
}

#[test]
fn mcp_config_type_inference_and_refusals() {
    // Explicit enabled overrides disabled.
    let both = ok_parse(
        r#"{"mcpServers": {"x": {"command": "true", "enabled": true, "disabled": true}}}"#,
        None,
    );
    assert!(both[0].enabled);

    // Disabled true without enabled -> false.
    let dis = ok_parse(
        r#"{"mcpServers": {"x": {"command": "true", "disabled": true}}}"#,
        None,
    );
    assert!(!dis[0].enabled);

    // sse refused with cited deprecation message at type field.
    let sse_err = err_parse(
        r#"{"mcpServers": {"s": {"type": "sse", "url": "https://example.com/sse"}}}"#,
        None,
    );
    assert!(
        matches!(sse_err, McpConfigError::Field { ref field, ref reason } if field == "mcpServers.s.type" && reason.contains("deprecated")),
        "{sse_err}"
    );

    // ws refused as unsupported type.
    let ws_err = err_parse(
        r#"{"mcpServers": {"s": {"type": "ws", "url": "wss://example.com/ws"}}}"#,
        None,
    );
    assert!(
        matches!(ws_err, McpConfigError::Field { ref field, .. } if field == "mcpServers.s.type"),
        "{ws_err}"
    );

    // Missing command for stdio.
    let e_cmd = err_parse(
        r#"{"mcpServers": {"foo": {"type": "stdio", "args": ["a"]}}}"#,
        None,
    );
    assert!(
        matches!(e_cmd, McpConfigError::Field { ref field, .. } if field == "mcpServers.foo.command"),
        "{e_cmd}"
    );
    let e_cmd_empty = err_parse(
        r#"{"mcpServers": {"foo": {"type": "stdio", "command": "  "}}}"#,
        None,
    );
    assert!(
        matches!(e_cmd_empty, McpConfigError::Field { ref field, .. } if field == "mcpServers.foo.command"),
        "{e_cmd_empty}"
    );
    let e_cmd_arr = err_parse(r#"{"mcpServers": {"foo": {"command": []}}}"#, None);
    assert!(
        matches!(e_cmd_arr, McpConfigError::Field { ref field, .. } if field == "mcpServers.foo.command"),
        "{e_cmd_arr}"
    );

    // Missing url or bad scheme for http (error must not echo URL query secret).
    let secret_url = "https://mcp.example.com/mcp?token=top-secret-query-val";
    let e_url = err_parse(r#"{"mcpServers": {"foo": {"type": "http"}}}"#, None);
    assert!(
        matches!(e_url, McpConfigError::Field { ref field, .. } if field == "mcpServers.foo.url"),
        "{e_url}"
    );
    let e_url2 = err_parse(
        &format!(
            r#"{{"mcpServers": {{"foo": {{"type": "http", "url": "{secret_url}", "headers": {{"bad": 12}}}}}}}}"#
        ),
        None,
    );
    assert!(
        !e_url2.to_string().contains("top-secret-query-val"),
        "URL secret leaked in error: {e_url2}"
    );
    assert!(
        !e_url2.to_string().contains("bad") || !e_url2.to_string().contains("12"),
        "header value should not be echoed"
    );

    // env rejects bool/null/object/array with field naming env key and env key path.
    for bad_val in [json!(true), Value::Null, json!({"a": 1}), json!([1, 2])] {
        let doc = json!({"mcpServers": {"foo": {"command": "node", "env": {"BAD_KEY": bad_val}}}})
            .to_string();
        let err = err_parse(&doc, None);
        assert!(
            matches!(err, McpConfigError::Field { ref field, .. } if field == "mcpServers.foo.env.BAD_KEY"),
            "bad env {bad_val} -> {err}"
        );
    }
    // Also environment alias naming `environment` in error field path.
    let doc_env2 = r#"{"mcp": {"foo": {"type": "local", "command": ["node"], "environment": {"ENV_ALIAS_KEY": true}}}}"#;
    let err_env2 = err_parse(doc_env2, None);
    assert!(
        matches!(err_env2, McpConfigError::Field { ref field, .. } if field == "mcp.foo.environment.ENV_ALIAS_KEY"),
        "{err_env2}"
    );

    // args non-string rejected.
    let err_args = err_parse(
        r#"{"mcpServers": {"foo": {"command": "node", "args": ["ok", 5]}}}"#,
        None,
    );
    assert!(
        matches!(err_args, McpConfigError::Field { ref field, .. } if field == "mcpServers.foo.args[1]"),
        "{err_args}"
    );

    // Unknown protocol rejected.
    let err_proto = err_parse(
        r#"{"mcpServers": {"foo": {"command": "node", "protocol": "bogus"}}}"#,
        None,
    );
    assert!(
        matches!(err_proto, McpConfigError::Field { ref field, .. } if field == "mcpServers.foo.protocol"),
        "{err_proto}"
    );

    // Malformed JSON -> InvalidJson (not MissingRoot), no stored mutation possible (pure).
    let bad_json = err_parse("{not json", None);
    assert!(
        matches!(bad_json, McpConfigError::InvalidJson { .. }),
        "{bad_json}"
    );

    // Oversize document refused with InputTooLarge.
    let huge = " ".repeat(MAX_JSON_IMPORT_BYTES + 1);
    let over = err_parse(&huge, None);
    assert!(
        matches!(over, McpConfigError::InputTooLarge { .. }),
        "{over}"
    );
}

#[test]
fn mcp_config_refuses_input_prompts_anywhere_without_echoing_values() {
    let doc = r#"{
        "mcpServers": {
            "f": {
                "type": "stdio",
                "command": "node",
                "env": {"SECRET_TOKEN": "${input:api-key}"}
            }
        }
    }"#;
    let err = err_parse(doc, None);
    assert!(
        matches!(err, McpConfigError::Field { ref field, .. } if field.contains("f.env")),
        "input prompt named with field path: {err}"
    );

    // Also inside args array or nested url query or headers.
    let doc2 = r#"{"mcpServers": {"g": {"command": "node", "args": ["--key=${input:pass}"]}}}"#;
    assert!(
        matches!(err_parse(doc2, None), McpConfigError::Field { ref field, .. } if field.contains("g.args")),
        "args input prompt field"
    );

    // Deeply nested object inside ignored key should still not slip input prompts through if in env/args/headers; unknown keys like tools ignored.
    let tools_ok = ok_parse(
        r#"{"mcpServers": {"h": {"command": "node", "tools": {"exclude": ["a"]}, "unknownKey": {"nested": 1}}}}"#,
        None,
    );
    assert_eq!(tools_ok.len(), 1);
}

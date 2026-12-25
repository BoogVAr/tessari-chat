//! Pure unit tests for JSON-RPC framing, SSE parsing, Base64, PKCE, headers and tool result shaping.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::client::{
    parse_tools_page, sanitize_tool_text, shape_tool_call_result, McpToolInfo,
    MAX_TOOL_RESULT_CHARS,
};
use super::encoding::{
    base64_decode, base64_encode, base64url_nopad, decode_header_value, encode_header_value,
};
use super::error::McpError;
use super::headers::{mirror_x_mcp_headers, validate_x_mcp_headers};
use super::jsonrpc::{
    decode_incoming, encode_line, merge_modern_meta, IncomingMessage, OutboundRequest,
    MAX_FRAME_BYTES,
};
use super::oauth_pkce::{
    canonical_resource_uri, constant_time_str_eq, generate_pkce, generate_state,
    pkce_challenge_s256,
};
use super::sse::SseDecoder;

fn un_ok<T>(r: Result<T, McpError>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("expected Ok, got error: {e}"),
    }
}

#[test]
fn jsonrpc_line_compact_and_roundtrip_and_limits() {
    let params = merge_modern_meta(
        json!({"name": "t", "arguments": {"s": "line1\nline2\r\n\"q\""}}),
        "2026-07-28",
        "tessari-chat",
        "0.0.1",
    );
    let req = OutboundRequest {
        jsonrpc: "2.0",
        id: 7,
        method: "tools/call",
        params,
    };
    let line = un_ok(encode_line(&req));
    assert_eq!(line.last().copied(), Some(b'\n'));
    assert_eq!(
        line.iter().filter(|b| **b == b'\n').count(),
        1,
        "no embedded newline on wire"
    );

    let meta = &req.params.get("_meta").unwrap_or(&Value::Null).clone();
    assert_eq!(
        meta.get("io.modelcontextprotocol/protocolVersion")
            .and_then(Value::as_str),
        Some("2026-07-28")
    );
    assert_eq!(
        meta.get("io.modelcontextprotocol/clientCapabilities")
            .map(|v| v.is_object()),
        Some(true)
    );
    assert_eq!(
        meta.get("io.modelcontextprotocol/clientInfo")
            .and_then(|v| v.get("name"))
            .and_then(Value::as_str),
        Some("tessari-chat")
    );

    // Null params become an object holding _meta.
    let null_meta = merge_modern_meta(Value::Null, "2026-07-28", "c", "1");
    assert_eq!(
        null_meta
            .get("_meta")
            .and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"))
            .and_then(Value::as_str),
        Some("2026-07-28")
    );

    let decoded = un_ok(decode_incoming(
        b"{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"ok\":true}}\n",
    ));
    match decoded {
        IncomingMessage::Response(r) => {
            assert_eq!(r.id, 7);
            assert_eq!(
                r.outcome
                    .ok()
                    .and_then(|v| v.get("ok").and_then(Value::as_bool)),
                Some(true)
            );
        }
        other => panic!("expected response, got {other:?}"),
    }

    let rpc_err = un_ok(decode_incoming(b"{\"jsonrpc\":\"2.0\",\"id\":9,\"error\":{\"code\":-32022,\"message\":\"Unsupported\",\"data\":{\"supported\":[\"2026-07-28\"]}}}\n"));
    match rpc_err {
        IncomingMessage::Response(r) => match r.outcome {
            Err(McpError::Rpc {
                code,
                supported_versions,
                ..
            }) => {
                assert_eq!(code, -32022);
                assert_eq!(supported_versions, vec!["2026-07-28".to_string()]);
            }
            other => panic!("expected Rpc error outcome, got {other:?}"),
        },
        other => panic!("expected response error, got {other:?}"),
    }

    let notif = un_ok(decode_incoming(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"progress\":1}}\n"));
    assert!(
        matches!(notif, IncomingMessage::Notification(ref m) if m == "notifications/progress"),
        "{notif:?}"
    );

    // Server-initiated request with id on stdio is rejected as protocol violation.
    assert!(decode_incoming(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"sampling/createMessage\"}\n"
    )
    .is_err());
    // Oversize frame refused with FrameTooLarge.
    let huge = vec![b' '; MAX_FRAME_BYTES + 1];
    assert!(
        matches!(decode_incoming(&huge), Err(McpError::FrameTooLarge { .. })),
        "oversize frame must refuse FrameTooLarge"
    );
    // Malformed JSON refused.
    assert!(decode_incoming(b"{bad json}\n").is_err());
}

#[test]
fn sse_decoder_handles_comments_multiline_crlf_and_chunk_splits() {
    let mut dec = SseDecoder::new();
    let chunks: Vec<&[u8]> = vec![
        b": heartbeat comment\r\nevent: message\r\ndata: {\"jsonrpc\":\"2",
        b".0\",\"id\":99,",
        b"\r\ndata: \"part2\"}\r\n\r\n",
        b"data: {\"id\":1,\"result\":{\"text\":\"hi\"}}\n\n",
        b"id: 55\ndata: trailing-no-blank",
    ];
    let mut all = Vec::new();
    for c in chunks {
        all.extend(un_ok(dec.push(c)));
    }
    assert_eq!(
        all.len(),
        2,
        "two terminated events emitted across chunk boundaries: {all:?}"
    );
    assert_eq!(
        all[0].data, "{\"jsonrpc\":\"2.0\",\"id\":99,\n\"part2\"}",
        "multi data lines joined with LF: {}",
        all[0].data
    );
    assert_eq!(all[1].data, "{\"id\":1,\"result\":{\"text\":\"hi\"}}");
    let rest = un_ok(dec.push(b"\n\n"));
    assert_eq!(
        rest.len(),
        1,
        "buffered id + trailing data lines flushed on blank line"
    );
    assert_eq!(rest[0].data, "trailing-no-blank");
    // Remaining partial event without blank-line terminator is discarded on finish per SSE spec.
    let fin = un_ok(dec.finish());
    assert!(
        fin.is_empty(),
        "unterminated trailing event discarded: {fin:?}"
    );

    // Oversize SSE buffer refused and reset so it cannot wedge.
    let mut dec2 = SseDecoder::new();
    let big = vec![b'a'; super::sse::MAX_SSE_BUFFER_BYTES + 10];
    assert!(
        matches!(dec2.push(&big), Err(McpError::FrameTooLarge { .. })),
        "oversize SSE buffer refused with FrameTooLarge"
    );
    assert!(
        un_ok(dec2.push(b"data: ok\n\n")).len() == 1,
        "decoder recovers after clearing oversize buffer"
    );
}

#[test]
fn base64_and_header_value_encoding_spec_vectors() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(
        base64_decode("Zm9v")
            .map_err(|e| e.to_string())
            .ok()
            .as_deref(),
        Some(&b"foo"[..])
    );
    assert!(
        base64_decode("not valid base64!!!").is_err(),
        "invalid chars refused"
    );
    assert!(base64_decode("Zm8").is_err(), "bad length refused");
    assert!(
        base64_decode("=m8=").is_err(),
        "bad padding position refused"
    );

    assert_eq!(
        base64url_nopad(b"\xfb\xff\xff"),
        "-___",
        "base64url uses - and _ and no padding"
    );
    assert!(!base64url_nopad(b"abc").contains('='));

    // Exact 5 vectors from spec Value Encoding table (streamable-http.mdx L520-524).
    let vectors = [
        ("us-west1", "us-west1"),
        ("Hello, \u{4e16}\u{754c}", "=?base64?SGVsbG8sIOS4lueVjA==?="),
        (" padded ", "=?base64?IHBhZGRlZCA=?="),
        ("line1\nline2", "=?base64?bGluZTEKbGluZTI=?="),
        ("=?base64?literal?=", "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="),
    ];
    for (raw, encoded) in vectors {
        let got = encode_header_value(raw);
        assert_eq!(got, encoded, "encode vector mismatch for {raw:?}");
        let dec = un_ok(decode_header_value(&got));
        assert_eq!(dec, raw, "decode round-trip vector mismatch for {raw:?}");
    }
}

#[test]
fn pkce_rfc7636_vector_and_state_and_canonical_resource() {
    let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        pkce_challenge_s256(v),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );

    let pair = generate_pkce();
    assert_eq!(
        pair.verifier.len(),
        43,
        "32-byte base64url verifier is 43 chars"
    );
    assert!(pair
        .verifier
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    assert_eq!(pair.challenge, pkce_challenge_s256(&pair.verifier));
    assert!(
        !format!("{pair:?}").contains(&pair.verifier),
        "Debug must not leak code_verifier"
    );

    let s1 = generate_state();
    let s2 = generate_state();
    assert_eq!(s1.len(), 64);
    assert!(s1.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(s1, s2);

    assert!(constant_time_str_eq("abc-def", "abc-def"));
    assert!(!constant_time_str_eq("abc-def", "abc-dEg"));
    assert!(!constant_time_str_eq("abc", "abc-longer"));

    assert!(
        canonical_resource_uri("HTTPS://MCP.Example.COM:443/mcp#ignored").is_err(),
        "fragment must be REFUSED per spec L239-242"
    );
    assert_eq!(
        un_ok(canonical_resource_uri("HTTPS://MCP.Example.COM:443/mcp")),
        "https://mcp.example.com/mcp"
    );
    assert_eq!(
        un_ok(canonical_resource_uri("https://mcp.example.com/")),
        "https://mcp.example.com",
        "no trailing root slash per spec L244"
    );
    assert_eq!(
        un_ok(canonical_resource_uri("https://mcp.example.com")),
        "https://mcp.example.com"
    );
    assert_eq!(
        un_ok(canonical_resource_uri("https://mcp.example.com:8443")),
        "https://mcp.example.com:8443"
    );
    assert_eq!(
        un_ok(canonical_resource_uri("https://mcp.example.com/server/mcp")),
        "https://mcp.example.com/server/mcp"
    );
    assert!(
        canonical_resource_uri("mcp.example.com").is_err(),
        "missing scheme refused"
    );
    assert!(
        canonical_resource_uri("file:///tmp/x").is_err(),
        "non-http scheme refused"
    );
    assert!(
        canonical_resource_uri("https://user:pass@mcp.example.com/mcp").is_err(),
        "userinfo refused"
    );
}

#[test]
fn x_mcp_header_validation_and_mirror_rules() {
    let valid_schema = json!({
        "type": "object",
        "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "count": {"type": "integer", "x-mcp-header": "Count"},
            "flag": {"type": "boolean", "x-mcp-header": "Flag"},
            "opt": {"type": "string", "x-mcp-header": "Opt"},
            "nil": {"type": "string", "x-mcp-header": "Nil"},
            "nested": {
                "type": "object",
                "properties": {
                    "city": {"type": "string", "x-mcp-header": "City"}
                }
            }
        }
    });
    assert!(
        validate_x_mcp_headers(&valid_schema).is_ok(),
        "valid schema must pass: {:?}",
        validate_x_mcp_headers(&valid_schema)
    );
    let args = json!({
        "region": "us-west1",
        "count": 42,
        "flag": true,
        "opt": null,
        "nested": {"city": " padded \u{4e16}\u{754c} "}
    });
    let h = match mirror_x_mcp_headers(&valid_schema, &args) {
        Ok(m) => m,
        Err(e) => panic!("mirror failed: {e}"),
    };
    assert_eq!(
        h.get("Mcp-Param-Region").map(String::as_str),
        Some("us-west1")
    );
    assert_eq!(h.get("Mcp-Param-Count").map(String::as_str), Some("42"));
    assert_eq!(h.get("Mcp-Param-Flag").map(String::as_str), Some("true"));
    assert_eq!(
        h.get("Mcp-Param-City").map(String::as_str),
        Some("=?base64?IHBhZGRlZCDkuJbnlYwg?=")
    );
    assert!(
        !h.contains_key("Mcp-Param-Opt"),
        "null parameter header MUST be omitted"
    );
    assert!(
        !h.contains_key("Mcp-Param-Nil"),
        "absent parameter header MUST be omitted"
    );

    // All invalid constraint branches must reject tool from HTTP offer.
    let invalids = [
        json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
        json!({"properties": {"a": {"type": "string", "x-mcp-header": "Bad Name"}}}),
        json!({"properties": {"a": {"type": "string", "x-mcp-header": "Bad\r\nName"}}}),
        json!({"properties": {"a": {"type": "string", "x-mcp-header": "N"}, "b": {"type": "string", "x-mcp-header": "n"}}}),
        json!({"properties": {"a": {"type": "number", "x-mcp-header": "Num"}}}),
        json!({"properties": {"a": {"type": "array", "x-mcp-header": "Arr"}}}),
        json!({"properties": {"a": {"type": "array", "items": {"type": "string", "x-mcp-header": "Item"}}}}),
        json!({"properties": {"a": {"oneOf": [{"type": "string", "x-mcp-header": "InOneOf"}]}}}),
        json!({"properties": {"a": {"type": "string", "$ref": "#/x", "allOf": [{"x-mcp-header": "Bad"}]}}}),
    ];
    for schema in invalids {
        assert!(
            validate_x_mcp_headers(&schema).is_err(),
            "schema MUST be rejected: {schema}"
        );
    }

    // Out-of-range integer (> 2^53 - 1) refused with non-secret field error.
    let int_schema = json!({"properties": {"big": {"type": "integer", "x-mcp-header": "Big"}}});
    let big_args = json!({"big": 9_007_199_254_740_992_i64});
    let err = match mirror_x_mcp_headers(&int_schema, &big_args) {
        Err(e) => e,
        Ok(m) => panic!("expected range refusal, got headers {m:?}"),
    };
    assert!(
        err.contains("Big") || err.contains("big"),
        "field name in error: {err}"
    );
    assert!(
        !err.contains("9007199254740992"),
        "numeric value omitted from error reason: {err}"
    );
}

#[test]
fn tools_page_and_call_result_shaping_and_untrusted_sanitize() {
    let page = json!({
        "tools": [
            {"name": "a", "description": "desc", "inputSchema": {"type": "object", "properties": {"x": {"type": "number"}}, "required": ["x"]}},
            {"name": "b", "inputSchema": {"type": "object"}}
        ],
        "nextCursor": "page-2"
    });
    let (tools, next) = match parse_tools_page(&page) {
        Ok(v) => v,
        Err(e) => panic!("parse_tools_page failed: {e}"),
    };
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "a");
    assert_eq!(
        tools[0].input_schema["required"],
        json!(["x"]),
        "input schema passed through verbatim"
    );
    assert_eq!(next.as_deref(), Some("page-2"));

    // Missing name or non-object inputSchema refused with protocol error.
    assert!(parse_tools_page(&json!({"tools": [{"inputSchema": {"type": "object"}}]})).is_err());
    assert!(
        parse_tools_page(&json!({"tools": [{"name": "x", "inputSchema": "not-an-object"}]}))
            .is_err()
    );

    // CallToolResult: text concat + non-text placeholder + isError.
    let r1 = un_ok(shape_tool_call_result(&json!({
        "content": [{"type": "text", "text": "alpha"}, {"type": "image", "data": "BASE64HUGE"}, {"type": "text", "text": "omega"}]
    })));
    assert!(!r1.is_error);
    assert!(
        r1.text.contains("alpha") && r1.text.contains("omega"),
        "text blocks joined: {}",
        r1.text
    );
    assert!(
        !r1.text.contains("BASE64HUGE"),
        "base64 payload never dumped into model context"
    );
    assert!(r1.text.contains("image"), "placeholder names block type");

    let r2 = un_ok(shape_tool_call_result(&json!({
        "content": [{"type": "text", "text": "bad input detail"}], "isError": true
    })));
    assert!(
        r2.is_error,
        "isError:true preserved as tool error outcome (not transport error)"
    );
    assert_eq!(r2.text, "bad input detail");

    // InputRequiredResult fail-closed via resultType, inputRequests, requestState or missing content.
    for mrtr in [
        json!({"resultType": "input_required", "inputRequests": {"a": {}}}),
        json!({"resultType": "input_required", "requestState": "opaque"}),
        json!({"inputRequests": {"a": {}}, "requestState": "s"}),
    ] {
        let err = match shape_tool_call_result(&mrtr) {
            Err(e) => e,
            Ok(o) => panic!("expected fail-closed UnsupportedInteraction, got {o:?}"),
        };
        assert_eq!(err, McpError::UnsupportedInteraction);
        assert_eq!(
            err.to_string(),
            "MCP server requested unsupported input/elicitation interaction"
        );
    }

    // Bounded output cap + control char stripping.
    let big_text = "a".repeat(MAX_TOOL_RESULT_CHARS + 5_000) + "\u{0}\u{7}\n\tend";
    let r_big = un_ok(shape_tool_call_result(
        &json!({"content": [{"type": "text", "text": big_text}]}),
    ));
    assert!(
        r_big.text.chars().count() <= MAX_TOOL_RESULT_CHARS + 64,
        "text capped: {}",
        r_big.text.chars().count()
    );
    assert!(
        r_big.text.contains("truncated"),
        "explicit truncation marker present"
    );

    let clean = sanitize_tool_text("ok\u{0}\u{1}\x1b[31mred\nnext\tcol");
    assert!(
        !clean.contains('\u{0}') && !clean.contains('\u{1}') && !clean.contains('\u{1b}'),
        "control chars stripped: {clean:?}"
    );
    assert!(
        clean.contains('\n') && clean.contains('\t'),
        "newline and tab preserved"
    );

    let _: BTreeMap<String, String> = BTreeMap::new();
    let _: McpToolInfo = McpToolInfo {
        name: String::new(),
        description: String::new(),
        input_schema: Value::Null,
    };
}

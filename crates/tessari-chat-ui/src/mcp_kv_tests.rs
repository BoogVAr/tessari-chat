use crate::mcp_kv::{parse_kv_rows_loose, serialize_kv_rows, KvKind};
use crate::mcp_state::{parse_env_lines, parse_header_lines};

#[test]
fn mcp_kv_serialize_env_and_headers_skips_blank_rows_and_formats_lines() {
    let env_rows = vec![
        ("FOO".to_string(), "bar".to_string()),
        ("".to_string(), "".to_string()),
        ("TOKEN".to_string(), "ab=cd".to_string()),
    ];
    assert_eq!(
        serialize_kv_rows(KvKind::Env, &env_rows),
        "FOO=bar\nTOKEN=ab=cd"
    );

    let hdr_rows = vec![
        ("Authorization".to_string(), "Bearer abc".to_string()),
        ("   ".to_string(), "".to_string()),
        ("X-Trace".to_string(), "a=b c".to_string()),
    ];
    let htxt = serialize_kv_rows(KvKind::Headers, &hdr_rows);
    assert_eq!(htxt, "Authorization: Bearer abc\nX-Trace: a=b c");
    let parsed = parse_header_lines(&htxt).unwrap_or_else(|e| panic!("hdr parse: {e}"));
    assert_eq!(
        parsed.get("Authorization").map(String::as_str),
        Some("Bearer abc")
    );
    assert_eq!(parsed.get("X-Trace").map(String::as_str), Some("a=b c"));

    let e_map = parse_env_lines(&serialize_kv_rows(KvKind::Env, &env_rows))
        .unwrap_or_else(|e| panic!("env parse: {e}"));
    assert_eq!(e_map.get("TOKEN").map(String::as_str), Some("ab=cd"));
}

#[test]
fn mcp_kv_empty_key_with_value_is_emitted_so_validator_refuses_without_echoing_value() {
    let rows = vec![("".to_string(), "TOPSECRET-VALUE".to_string())];
    let txt = serialize_kv_rows(KvKind::Env, &rows);
    let err = parse_env_lines(&txt).expect_err("empty key with value must be refused");
    assert!(
        !err.contains("TOPSECRET-VALUE"),
        "error never echoes value: {err}"
    );
}

#[test]
fn mcp_kv_parse_loose_preserves_partial_lines_and_empty_secret_values_for_edit() {
    // Edit-loaded masked form has KEY= lines (empty values keep stored secret).
    let edit_text = "API_KEY=\nREGION=eu\n";
    let rows = parse_kv_rows_loose(edit_text, KvKind::Env);
    assert_eq!(
        rows,
        vec![
            ("API_KEY".to_string(), "".to_string()),
            ("REGION".to_string(), "eu".to_string()),
        ]
    );
    assert_eq!(serialize_kv_rows(KvKind::Env, &rows), "API_KEY=\nREGION=eu");

    let hdr = parse_kv_rows_loose("Authorization: Bearer x y\nBrokenLine", KvKind::Headers);
    assert_eq!(
        hdr,
        vec![
            ("Authorization".to_string(), "Bearer x y".to_string()),
            ("BrokenLine".to_string(), "".to_string()),
        ]
    );
}

#[test]
fn mcp_kv_blank_list_serializes_to_empty_string_and_parses_to_zero_rows() {
    assert_eq!(serialize_kv_rows(KvKind::Env, &[]), "");
    assert!(parse_kv_rows_loose("", KvKind::Env).is_empty());
    assert!(parse_kv_rows_loose("\n   \n", KvKind::Headers).is_empty());
}

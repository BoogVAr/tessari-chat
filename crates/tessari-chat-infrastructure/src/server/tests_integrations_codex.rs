//! Temp-dir tests for Codex profile connector, detectBin and integration catalog.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::tests_integrations_claude::TempDir;
use super::{
    build_catalog, codex_connect, codex_disconnect, codex_home, codex_is_connected,
    detect_bin_in_dirs, is_configurable_tool, min_context_for, render_profile,
};

fn profile_file(dir: &Path) -> PathBuf {
    dir.join("tessari-chat.config.toml")
}

#[test]
fn codex_profile_exact_toml_escaping_env_key_and_context_lines() {
    let tricky = "m\"x\\y\n\u{7}z";
    let text = render_profile("http://127.0.0.1:48731/v1", tricky, true, Some(32768));
    assert!(
        text.starts_with("# Managed by Tessari Chat"),
        "owner header first"
    );
    let parsed: toml::Value = toml::from_str(&text).expect("rendered profile is valid TOML");
    assert_eq!(
        parsed["model"].as_str(),
        Some(tricky),
        "quotes, backslash and control chars round-trip safely"
    );
    assert_eq!(parsed["model_provider"].as_str(), Some("tessari-chat"));
    assert_eq!(parsed["model_context_window"].as_integer(), Some(32768));
    assert_eq!(
        parsed["model_auto_compact_token_limit"].as_integer(),
        Some(24576)
    );
    let prov = &parsed["model_providers"]["tessari-chat"];
    assert_eq!(prov["name"].as_str(), Some("Tessari Chat"));
    assert_eq!(prov["base_url"].as_str(), Some("http://127.0.0.1:48731/v1"));
    assert_eq!(
        prov["env_key"].as_str(),
        Some("TESSARI_CHAT_API_KEY"),
        "env_key names variable, never inline secret"
    );

    let unkeyed = render_profile("http://127.0.0.1:1/v1", "m", false, None);
    let p2: toml::Value = toml::from_str(&unkeyed).expect("valid toml unkeyed");
    assert!(
        p2["model_providers"]["tessari-chat"]
            .get("env_key")
            .is_none(),
        "no env_key when unkeyed"
    );
    assert!(
        p2.get("model_context_window").is_none(),
        "no context lines when window unknown"
    );
    assert!(p2.get("model_auto_compact_token_limit").is_none());
}

#[test]
fn codex_profile_write_disconnect_and_base_config_untouched() {
    let tmp = TempDir::new("codex-basic");
    let base = tmp.path().join("config.toml");
    std::fs::write(&base, "# user base config\nmodel = \"user-base\"\n").expect("seed base");

    codex_connect(
        tmp.path(),
        "local-codex-model",
        "http://127.0.0.1:48731/v1",
        Some("k"),
        Some(65536),
    )
    .expect("codex connect");
    assert!(codex_is_connected(tmp.path()));
    assert!(profile_file(tmp.path()).exists());
    let after_base = std::fs::read_to_string(&base).expect("base");
    assert_eq!(
        after_base, "# user base config\nmodel = \"user-base\"\n",
        "base config.toml NEVER modified"
    );

    let deleted = codex_disconnect(tmp.path()).expect("codex disconnect");
    assert!(deleted && !profile_file(tmp.path()).exists());
    assert!(base.exists(), "base config.toml never deleted");
    assert!(!codex_disconnect(tmp.path()).expect("idempotent second disconnect"));

    // Never create base config.toml on a fresh directory.
    let fresh = TempDir::new("codex-fresh");
    codex_connect(fresh.path(), "m", "http://127.0.0.1:1234/v1", None, None)
        .expect("connect fresh");
    assert!(
        !fresh.path().join("config.toml").exists(),
        "base config.toml not even created"
    );
    codex_disconnect(fresh.path()).expect("disconnect fresh");
    assert!(!fresh.path().join("config.toml").exists());

    // Non-owned profile preserved on write and on delete.
    let owned_conflict = TempDir::new("codex-owner");
    let p = profile_file(owned_conflict.path());
    std::fs::write(&p, "# User's own profile\nmodel = \"mine\"\n").expect("seed user profile");
    assert!(
        codex_connect(
            owned_conflict.path(),
            "m",
            "http://127.0.0.1:1234/v1",
            None,
            None
        )
        .is_err(),
        "non-owned profile write refused"
    );
    assert_eq!(
        std::fs::read_to_string(&p).unwrap_or_default(),
        "# User's own profile\nmodel = \"mine\"\n"
    );
    assert!(
        codex_disconnect(owned_conflict.path()).is_err(),
        "non-owned profile delete refused"
    );
    assert!(p.exists(), "non-owned profile preserved");

    // CODEX_HOME expansion.
    let home = PathBuf::from("/home/bob");
    assert_eq!(codex_home(&home, Some("~")), home);
    assert_eq!(codex_home(&home, Some("~/mycodex")), home.join("mycodex"));
    assert_eq!(codex_home(&home, Some("/tmp/cx")), PathBuf::from("/tmp/cx"));
    assert_eq!(codex_home(&home, None), home.join(".codex"));
    assert_eq!(codex_home(&home, Some("")), home.join(".codex"));
}

#[cfg(unix)]
#[test]
fn detect_bin_finds_only_executable_files_in_dirs() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new("detectbin");
    let bin_dir = tmp.path().join("bin");
    let missing_dir = tmp.path().join("missing");
    std::fs::create_dir_all(&bin_dir).expect("mkdir bin");

    let exe = bin_dir.join("mytool");
    std::fs::write(&exe, "#!/bin/sh\n").expect("write exe");
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod exe");

    let plain = bin_dir.join("plainfile");
    std::fs::write(&plain, "data").expect("write plain");
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).expect("chmod plain");

    let dir_entry = bin_dir.join("dirbin");
    std::fs::create_dir_all(&dir_entry).expect("mkdir dirbin");

    let dirs = vec![missing_dir, bin_dir.clone()];
    assert_eq!(
        detect_bin_in_dirs("mytool", &dirs).as_deref(),
        Some(exe.as_path())
    );
    assert_eq!(
        detect_bin_in_dirs("plainfile", &dirs),
        None,
        "non-executable file not detected as binary"
    );
    assert_eq!(
        detect_bin_in_dirs("dirbin", &dirs),
        None,
        "directory not detected as binary"
    );
    assert_eq!(detect_bin_in_dirs("absent", &dirs), None);
}

#[test]
fn catalog_marks_only_verified_connectors_configurable_and_guides_honest() {
    let mut detected_names = HashSet::new();
    detected_names.insert("goose".to_string());
    let detect = |bin: &str| detected_names.contains(bin);

    let cat = build_catalog(&super::CatalogContext {
        bare_url: "http://127.0.0.1:48731",
        base_url: "http://127.0.0.1:48731/v1",
        prefix: "/v1",
        model: Some("local-model"),
        api_key: Some("k-1"),
        claude_connected: true,
        codex_connected: false,
        detect: &detect,
    });
    assert!(
        cat.len() >= 7 && cat.len() <= 12,
        "bounded curated catalog size: {}",
        cat.len()
    );
    let by_id: std::collections::HashMap<&str, &super::IntegrationInfo> =
        cat.iter().map(|c| (c.id.as_str(), c)).collect();

    for one_click in ["claude-code", "codex"] {
        let c = by_id[one_click];
        assert!(c.configurable && is_configurable_tool(one_click));
    }
    assert!(
        !by_id["claude-code"].requires_model,
        "Claude Code requiresModel=false per source"
    );
    assert!(by_id["codex"].requires_model);
    assert!(by_id["claude-code"].connected && !by_id["codex"].connected);

    assert_eq!(min_context_for("hermes"), Some(65536));
    assert_eq!(min_context_for("claude-code"), Some(32768));
    assert_eq!(min_context_for("unknown-tool"), None);

    let goose = by_id["goose"];
    assert!(!goose.configurable && !is_configurable_tool("goose"));
    assert!(!goose.connected, "Guide cards never claim Connected state");
    assert!(goose.detected, "detectBin closure result reflected");
    assert!(
        goose.guide_snippet.contains("GOOSE_PROVIDER")
            && goose.guide_snippet.contains("OPENAI_HOST")
            && goose.guide_snippet.contains("OPENAI_BASE_PATH"),
        "Goose env snippet exact: {}",
        goose.guide_snippet
    );
    assert!(goose.guide_snippet.contains("chat/completions"));

    for guide_id in ["kilo", "cline", "opencode", "hermes", "zed", "pi"] {
        let g = by_id
            .get(guide_id)
            .copied()
            .unwrap_or_else(|| panic!("catalog missing {guide_id}"));
        assert!(
            !g.configurable,
            "{guide_id} is an honest Guide card, not fake writer"
        );
        assert!(
            g.docs_url.starts_with("https://"),
            "official https docs URL for {guide_id}"
        );
        assert!(!g.steps.is_empty() && !g.guide_snippet.is_empty());
        assert!(!g.connected);
    }
}

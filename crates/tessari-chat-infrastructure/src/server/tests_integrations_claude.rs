//! Temp-directory contract tests for the Claude Code connector (never touches real ~/.claude).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use super::claude_connect::{output_cap, CLAUDE_MODEL_KEYS, CLAUDE_PROVIDER_SWITCHES};
use super::{claude_config_dir, claude_connect, claude_disconnect, claude_is_connected};
use crate::server::error::ServerError;

static DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let n = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("tessari-srv-s3-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("create temp dir");
        Self(p)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn settings_file(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).expect("read settings");
    serde_json::from_str(&text).expect("valid settings JSON")
}

#[cfg(unix)]
fn file_mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn claude_writes_exact_keys_bare_url_caps_and_placeholder() {
    assert_eq!(output_cap(100000), 8192);
    assert_eq!(output_cap(32768), 8192);
    assert_eq!(output_cap(16384), 4096);

    let tmp = TempDir::new("claude-keys");
    claude_connect(
        tmp.path(),
        "http://127.0.0.1:48731/",
        Some("local-model"),
        Some("sk-k"),
        Some(16384),
        false,
    )
    .expect("connect ok");
    let v = read_json(&settings_file(tmp.path()));
    assert_eq!(
        v["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:48731",
        "bare URL without /v1 and no trailing slash"
    );
    assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-k");
    assert_eq!(v["env"]["CLAUDE_CODE_DISABLE_TERMINAL_TITLE"], "1");
    for s in CLAUDE_PROVIDER_SWITCHES {
        assert_eq!(v["env"][s], "", "provider switch {s} cleared");
    }
    assert_eq!(v["env"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "16384");
    assert_eq!(v["env"]["CLAUDE_CODE_MAX_OUTPUT_TOKENS"], "4096");
    for k in CLAUDE_MODEL_KEYS {
        assert_eq!(v["env"][k], "local-model");
    }
    assert_eq!(v["model"], "local-model");
    assert!(claude_is_connected(tmp.path()));

    let tmp2 = TempDir::new("claude-none");
    claude_connect(
        tmp2.path(),
        "http://127.0.0.1:1234",
        None,
        None,
        None,
        false,
    )
    .expect("connect none");
    let v2 = read_json(&settings_file(tmp2.path()));
    assert_eq!(
        v2["env"]["ANTHROPIC_AUTH_TOKEN"], "tessari",
        "placeholder token when key empty"
    );
    assert!(
        v2["env"].get("ANTHROPIC_MODEL").is_none(),
        "model keys untouched when model None"
    );
    assert!(
        v2.get("model").is_none(),
        "top-level model omitted when model None"
    );
    assert!(
        v2["env"].get("CLAUDE_CODE_MAX_CONTEXT_TOKENS").is_none(),
        "context keys omitted when unknown"
    );
}

#[test]
fn claude_preserves_unrelated_keys_perms_sidecar_and_reconnect_previous() {
    let tmp = TempDir::new("claude-backup");
    let cfg = settings_file(tmp.path());
    std::fs::write(
        &cfg,
        r#"{"env":{"MY_VAR":"keep-me","ANTHROPIC_BASE_URL":"http://127.0.0.1:9999"},"theme":"dark","model":"user-model"}"#,
    )
    .expect("seed settings");

    claude_connect(
        tmp.path(),
        "http://127.0.0.1:5001",
        Some("m1"),
        None,
        Some(32768),
        false,
    )
    .expect("first connect");
    let sidecar = cfg.with_file_name("settings.json.tessari-backup.json");
    assert!(sidecar.exists(), "sidecar written beside config");
    let sc: Value = read_json(&sidecar);
    assert_eq!(
        sc["file_existed"], true,
        "file_existed recorded from first connect"
    );

    // Reconnect twice: original previous values must survive (never our own intermediate writes).
    claude_connect(
        tmp.path(),
        "http://127.0.0.1:5002",
        Some("m2"),
        None,
        Some(32768),
        false,
    )
    .expect("second connect");
    assert!(claude_is_connected(tmp.path()));
    let v = read_json(&cfg);
    assert_eq!(v["env"]["MY_VAR"], "keep-me");
    assert_eq!(v["theme"], "dark");
    assert_eq!(v["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:5002");
    assert_eq!(v["model"], "m2");

    let removed = claude_disconnect(tmp.path()).expect("disconnect");
    assert!(removed);
    assert!(!sidecar.exists(), "sidecar removed after disconnect");
    let after: Value = read_json(&cfg);
    assert_eq!(
        after["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:9999",
        "original prior URL restored after 2 connects"
    );
    assert_eq!(after["model"], "user-model", "original model restored");
    assert_eq!(after["env"]["MY_VAR"], "keep-me");
    assert!(
        after["env"].get("ANTHROPIC_AUTH_TOKEN").is_none(),
        "key we created removed on disconnect"
    );

    // New file created -> mode 0o600 and removed entirely on disconnect.
    let fresh = TempDir::new("claude-new");
    claude_connect(
        fresh.path(),
        "http://127.0.0.1:5003",
        Some("m"),
        None,
        None,
        false,
    )
    .expect("connect new");
    #[cfg(unix)]
    assert_eq!(
        file_mode(&settings_file(fresh.path())),
        0o600,
        "new settings.json owner-only 0o600"
    );
    claude_disconnect(fresh.path()).expect("disconnect new");
    assert!(
        !settings_file(fresh.path()).exists(),
        "created file deleted on disconnect when empty"
    );

    // Existing file permissions preserved.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let t2 = TempDir::new("claude-perms");
        let f = settings_file(t2.path());
        std::fs::write(&f, "{}").expect("write");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        claude_connect(
            t2.path(),
            "http://127.0.0.1:5004",
            Some("m"),
            None,
            None,
            false,
        )
        .expect("connect");
        assert_eq!(file_mode(&f), 0o640, "existing permissions preserved");
    }

    // Symlink stays a symlink pointing at its target.
    let sym_tmp = TempDir::new("claude-symlink");
    let real = sym_tmp.path().join("real-target.json");
    std::fs::write(&real, "{}").expect("write target");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&real, settings_file(sym_tmp.path())).expect("symlink");
        claude_connect(
            sym_tmp.path(),
            "http://127.0.0.1:5005",
            Some("m"),
            None,
            None,
            false,
        )
        .expect("connect symlink");
        assert!(
            std::fs::symlink_metadata(settings_file(sym_tmp.path()))
                .expect("meta")
                .file_type()
                .is_symlink(),
            "settings.json still symlink"
        );
        assert_eq!(
            read_json(&real)["env"]["ANTHROPIC_BASE_URL"],
            "http://127.0.0.1:5005",
            "target written through symlink"
        );
    }
}

#[test]
fn claude_disconnect_respects_user_edits_and_guards() {
    let tmp = TempDir::new("claude-edits");
    claude_connect(
        tmp.path(),
        "http://127.0.0.1:6001",
        Some("orig-m"),
        Some("k"),
        None,
        false,
    )
    .expect("connect");
    let cfg = settings_file(tmp.path());
    let mut v = read_json(&cfg);
    v["env"]["ANTHROPIC_MODEL"] = json!("user-edited-model");
    std::fs::write(&cfg, serde_json::to_vec(&v).expect("ser")).expect("user edit write");

    claude_disconnect(tmp.path()).expect("disconnect");
    let after = read_json(&cfg);
    assert_eq!(
        after["env"]["ANTHROPIC_MODEL"], "user-edited-model",
        "user manual edit NOT clobbered by Disconnect"
    );
    assert!(
        after["env"].get("ANTHROPIC_BASE_URL").is_none(),
        "unchanged ours URL removed/restored"
    );
    assert_eq!(v["env"]["ANTHROPIC_MODEL"], "user-edited-model");

    // Disconnect without sidecar leaves file byte-identical.
    let noside = TempDir::new("claude-noside");
    let raw = b"{\"env\":{\"ANTHROPIC_BASE_URL\":\"http://127.0.0.1:6002\"}}";
    std::fs::write(settings_file(noside.path()), raw).expect("seed");
    assert!(!claude_disconnect(noside.path()).expect("disconnect no sidecar"));
    assert_eq!(
        std::fs::read(settings_file(noside.path())).expect("read"),
        raw,
        "file untouched without sidecar"
    );

    // Foreign non-loopback URL conflict guard.
    let foreign = TempDir::new("claude-foreign");
    let fcfg = settings_file(foreign.path());
    std::fs::write(
        &fcfg,
        "{\"env\":{\"ANTHROPIC_BASE_URL\":\"https://api.anthropic.com\"}}",
    )
    .expect("seed foreign");
    let before = std::fs::read(&fcfg).expect("before");
    let err = claude_connect(
        foreign.path(),
        "http://127.0.0.1:6003",
        Some("m"),
        None,
        None,
        false,
    );
    assert!(
        matches!(err, Err(ServerError::Conflict(_))),
        "foreign URL refused with Conflict"
    );
    assert_eq!(
        std::fs::read(&fcfg).expect("after"),
        before,
        "foreign config unchanged on refusal"
    );

    claude_connect(
        foreign.path(),
        "http://127.0.0.1:6003",
        Some("m"),
        None,
        None,
        true,
    )
    .expect("override allowed with flag");
    assert_eq!(
        read_json(&fcfg)["env"]["ANTHROPIC_BASE_URL"],
        "http://127.0.0.1:6003"
    );
    claude_disconnect(foreign.path()).expect("disconnect restores foreign original");
    assert_eq!(
        read_json(&fcfg)["env"]["ANTHROPIC_BASE_URL"],
        "https://api.anthropic.com",
        "original foreign URL restored on Disconnect"
    );

    // Malformed or non-object settings refused without touching file.
    for bad in ["[1,2,3]", "{not json"] {
        let badt = TempDir::new("claude-bad");
        let bf = settings_file(badt.path());
        std::fs::write(&bf, bad).expect("seed bad");
        assert!(claude_connect(
            badt.path(),
            "http://127.0.0.1:6004",
            Some("m"),
            None,
            None,
            false
        )
        .is_err());
        assert_eq!(
            std::fs::read_to_string(&bf).expect("read bad"),
            bad,
            "bad file untouched"
        );
    }

    // Home/env expansion for CLAUDE_CONFIG_DIR.
    let home = PathBuf::from("/home/alice");
    assert_eq!(
        claude_config_dir(&home, Some("~/.custom-claude")),
        home.join(".custom-claude")
    );
    assert_eq!(
        claude_config_dir(&home, Some("/opt/cc")),
        PathBuf::from("/opt/cc")
    );
    assert_eq!(
        claude_config_dir(&home, Some("relative")),
        home.join(".claude")
    );
    assert_eq!(claude_config_dir(&home, None), home.join(".claude"));
}

//! `SH1` tests for read-only `ssh_config` parser and SSH input validators.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use tessari_chat_types::{
    validate_host_id, validate_port_u32, validate_remote_target_dir, validate_ssh_host_draft,
    RemoteTarget, SshHostDraft, DEFAULT_SSH_PORT,
};

use super::{parse_ssh_config_text, read_ssh_config_hosts};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "tessari-sh1-cfg-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap_or_else(|e| panic!("temp mkdir: {e}"));
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn base_draft() -> SshHostDraft {
    SshHostDraft {
        name: "dev1".to_string(),
        hostname: "10.1.1.1".to_string(),
        port: 22,
        username: "dev".to_string(),
        identity_file: None,
        added_from_config: false,
    }
}

#[test]
fn sh1_parser_multi_alias_comments_defaults_and_equals_form() {
    let text = concat!(
        "# top comment\n",
        "Host alpha beta\n",
        "    HostName 10.0.0.5   # inline comment\n",
        "    User=alice\n",
        "    Port 2222\n",
        "\n",
        "Host gamma\n",
        "  User bob\n",
        "\n",
        "Host delta\n",
        "  IdentityFile ~/.ssh/id_ed25519\n",
    );
    let cands = parse_ssh_config_text(text);
    assert_eq!(cands.len(), 4, "expected 4 concrete aliases: {cands:?}");

    let a = cands
        .iter()
        .find(|c| c.alias == "alpha")
        .unwrap_or_else(|| panic!("alpha missing"));
    assert_eq!(a.hostname, "10.0.0.5");
    assert_eq!(a.port, 2222);
    assert_eq!(a.username, "alice");
    assert_eq!(a.identity_file, None);

    let b = cands
        .iter()
        .find(|c| c.alias == "beta")
        .unwrap_or_else(|| panic!("beta missing"));
    assert_eq!(b.hostname, "10.0.0.5");
    assert_eq!(b.port, 2222);

    let g = cands
        .iter()
        .find(|c| c.alias == "gamma")
        .unwrap_or_else(|| panic!("gamma missing"));
    assert_eq!(g.hostname, "gamma", "HostName defaults to alias");
    assert_eq!(g.port, DEFAULT_SSH_PORT, "port defaults to 22");
    assert_eq!(g.username, "bob");

    let d = cands
        .iter()
        .find(|c| c.alias == "delta")
        .unwrap_or_else(|| panic!("delta missing"));
    assert_eq!(d.hostname, "delta");
    assert_eq!(d.username, "");
    assert_eq!(d.identity_file.as_deref(), Some("~/.ssh/id_ed25519"));

    let draft = a.to_draft();
    assert!(draft.added_from_config);
    assert_eq!(draft.name, "alpha");
    assert!(validate_ssh_host_draft(&draft).is_ok());
}

#[test]
fn sh1_parser_wildcards_include_and_global_defaults_never_leak() {
    let tmp = TempDir::new("include");
    let included = tmp.0.join("included.conf");
    fs::write(
        &included,
        "Host secret-included-host\n  HostName 10.9.9.9\n  User includeduser\n",
    )
    .unwrap_or_else(|e| panic!("write included: {e}"));

    let text = format!(
        "Include {}\nHost *\n  User globaluser\n  IdentityFile ~/.ssh/globalkey\nHost *.corp realcorp\n  User realuser\n  HostName corp.internal\nHost plain\n  HostName plain.example\n",
        included.to_string_lossy()
    );
    let cands = parse_ssh_config_text(&text);
    assert_eq!(
        cands.len(),
        2,
        "only concrete realcorp and plain expected: {cands:?}"
    );
    let aliases: Vec<&str> = cands.iter().map(|c| c.alias.as_str()).collect();
    assert_eq!(aliases, vec!["realcorp", "plain"]);
    for c in &cands {
        assert!(!c.alias.contains('*') && !c.alias.contains('?'));
        assert_ne!(c.username, "globaluser", "Host * defaults not merged");
        assert_eq!(c.identity_file, None);
    }
    assert_ne!(aliases.first().copied(), Some("secret-included-host"));
    let plain = cands
        .iter()
        .find(|c| c.alias == "plain")
        .unwrap_or_else(|| panic!("plain"));
    assert_eq!(plain.username, "");
}

#[test]
fn sh1_validators_refuse_injection_metachars_and_port_bounds() {
    assert!(validate_port_u32(0).is_err(), "port 0 must refuse");
    assert!(validate_port_u32(70000).is_err(), "port >65535 must refuse");
    assert_eq!(validate_port_u32(65535).ok(), Some(65535));
    assert_eq!(validate_port_u32(1).ok(), Some(1));

    let good = base_draft();
    assert!(
        validate_ssh_host_draft(&good).is_ok(),
        "valid control draft must pass"
    );

    for bad_name in [
        "-oProxyCommand=touch",
        "-x",
        "",
        "   ",
        "bad name",
        "a;id",
        "a|b",
        "a&b",
        "a$b",
        "a`b`",
        "a'b",
        "a\"b",
        "a(b)",
        "a!b",
        "a?b",
        "a*b",
        "a\u{0007}b",
    ] {
        let mut d = base_draft();
        d.name = bad_name.to_string();
        assert!(
            validate_ssh_host_draft(&d).is_err(),
            "bad name accepted: {bad_name:?}"
        );
    }
    let mut long_name = base_draft();
    long_name.name = "a".repeat(129);
    assert!(validate_ssh_host_draft(&long_name).is_err());

    for bad_host in [
        "-h",
        "-oProxyCommand=x",
        "host name",
        "host;id",
        "host|nc",
        "host$(id)",
        "",
    ] {
        let mut d = base_draft();
        d.hostname = bad_host.to_string();
        assert!(
            validate_ssh_host_draft(&d).is_err(),
            "bad hostname accepted: {bad_host:?}"
        );
    }
    let mut v6 = base_draft();
    v6.hostname = "fe80::1".to_string();
    assert!(
        validate_ssh_host_draft(&v6).is_ok(),
        "IPv6 colon hostname allowed"
    );

    for bad_user in ["-u", "user name", "user&who", "$(whoami)", "user>file"] {
        let mut d = base_draft();
        d.username = bad_user.to_string();
        assert!(
            validate_ssh_host_draft(&d).is_err(),
            "bad user accepted: {bad_user:?}"
        );
    }

    for bad_id in [
        Some("-oProxyCommand=x".to_string()),
        Some("~/.ssh/key\nbad".to_string()),
    ] {
        let mut d = base_draft();
        d.identity_file = bad_id;
        assert!(
            validate_ssh_host_draft(&d).is_err(),
            "bad identity path accepted"
        );
    }

    assert!(RemoteTarget::new("h1", "/srv/app").is_ok());
    assert!(validate_remote_target_dir("/srv/app").is_ok());
    for bad_dir in ["~/app", "relative/dir", "", "/a/../b", "/srv/\napp"] {
        assert!(
            RemoteTarget::new("h1", bad_dir).is_err(),
            "bad remote_dir accepted: {bad_dir:?}"
        );
    }
    assert!(validate_host_id("").is_err());
    assert!(validate_host_id("550e8400-e29b-41d4-a716-446655440001").is_ok());
}

#[test]
fn sh1_parser_filters_injection_blocks_keeps_valid_control() {
    let text = concat!(
        "Host -oProxyCommand=touch\n  HostName 10.0.0.9\n",
        "Host badname;id\n  HostName 10.0.0.10\n",
        "Host evilhost\n  HostName host$(id)\n",
        "Host evilport\n  Port 0\n",
        "Host evilbigport\n  Port 70000\n",
        "Host good-alias\n  HostName good.example.com\n",
    );
    let cands = parse_ssh_config_text(text);
    assert_eq!(cands.len(), 1, "only good-alias must survive: {cands:?}");
    assert_eq!(cands[0].alias, "good-alias");
    assert_eq!(cands[0].hostname, "good.example.com");
}

#[test]
fn sh1_read_ssh_config_readonly_source_guard_and_fixture_sha_unchanged() {
    let src = include_str!("ssh_config.rs");
    assert!(
        src.contains("File::open"),
        "parser must open via File::open"
    );
    for forbidden in [
        "OpenOptions",
        "fs::write",
        "create_dir_all",
        "remove_file",
        "set_permissions",
        "fs::rename",
    ] {
        assert!(
            !src.contains(forbidden),
            "parser source contains write-capable token {forbidden}"
        );
    }

    let tmp = TempDir::new("ro");
    let key_file = tmp.0.join("id_dummy");
    let marker = "PRIVATE-KEY-BYTES-MARKER-DO-NOT-READ";
    fs::write(&key_file, marker).unwrap_or_else(|e| panic!("write dummy key: {e}"));
    let cfg = tmp.0.join("ssh_config_fixture");
    let cfg_text = format!(
        "Host dev\n  HostName 127.0.0.1\n  User tester\n  IdentityFile {}\n",
        key_file.to_string_lossy()
    );
    fs::write(&cfg, &cfg_text).unwrap_or_else(|e| panic!("write cfg: {e}"));
    let before_sha = sha256_hex(&fs::read(&cfg).unwrap_or_default());
    let cands = read_ssh_config_hosts(&cfg).unwrap_or_else(|e| panic!("read cfg: {e}"));
    let after_sha = sha256_hex(&fs::read(&cfg).unwrap_or_default());
    assert_eq!(before_sha, after_sha, "fixture ssh config sha256 unchanged");
    assert_eq!(cands.len(), 1);
    assert_eq!(cands[0].identity_file.as_deref(), key_file.to_str());
    let json_c = serde_json::to_string(&cands).unwrap_or_default();
    assert!(
        !json_c.contains(marker),
        "private key file bytes never read into candidates"
    );

    let missing = tmp.0.join("no-such-ssh-config");
    let m = read_ssh_config_hosts(&missing).unwrap_or_else(|e| panic!("missing file ok: {e}"));
    assert!(m.is_empty());
    assert!(
        !missing.exists(),
        "parser never creates missing config file"
    );
}

//! `SH2` fixture-based tests for argument-array non-interactive SSH transport.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tessari_chat_types::{SshHost, DEFAULT_SSH_CONNECT_TIMEOUT_SECS};

use super::{
    build_ssh_argv, shell_quote, SshTransport, SshTransportError, SystemSshTransport,
    MAX_REMOTE_DIR_ENTRIES,
};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "tessari-sh2-ssh-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap_or_else(|e| panic!("temp mkdir: {e}"));
        Self(p)
    }

    fn fixture_script(&self) -> PathBuf {
        let script = self.0.join("fixture-ssh");
        let body = concat!(
            "#!/bin/sh\n",
            "d=${0%/*}\n",
            "printf '%s\\n' \"$@\" > \"$d/argv.log\"\n",
            "if [ -f \"$d/pid.on\" ]; then printf '%s\\n' \"$$\" > \"$d/pid.log\"; fi\n",
            "mode=$(cat \"$d/mode\" 2>/dev/null || printf 'ok')\n",
            "if [ \"$mode\" = \"hang\" ]; then while :; do :; done; fi\n",
            "if [ -f \"$d/stderr.txt\" ]; then cat \"$d/stderr.txt\" >&2; fi\n",
            "if [ -f \"$d/stdout.txt\" ]; then cat \"$d/stdout.txt\"; fi\n",
            "if [ -f \"$d/exit.code\" ]; then exit \"$(cat \"$d/exit.code\")\"; fi\n",
            "exit 0\n",
        );
        fs::write(&script, body).unwrap_or_else(|e| panic!("write fixture: {e}"));
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("chmod fixture: {e}"));
        script
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn host() -> SshHost {
    SshHost {
        id: "550e8400-e29b-41d4-a716-446655440001".to_string(),
        name: "devbox".to_string(),
        hostname: "10.0.0.7".to_string(),
        port: 2222,
        username: "alice".to_string(),
        identity_file: Some("/tmp/id key".to_string()),
        added_from_config: true,
    }
}

fn read_argv_lines(dir: &Path) -> Vec<String> {
    fs::read_to_string(dir.join("argv.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn sh2_shell_quote_and_remote_argv_exact_vector_and_injection_refusal() {
    assert_eq!(shell_quote("plain"), "'plain'");
    assert_eq!(shell_quote("a b"), "'a b'");
    assert_eq!(shell_quote("a'b"), "'a'\"'\"'b'");
    assert_eq!(shell_quote("-lead"), "'-lead'");

    let h = host();
    let cmd = "printf '%s' \"$(touch /tmp/pwn)\" `id`";
    let argv =
        build_ssh_argv(&h, "/srv/my app", cmd).unwrap_or_else(|e| panic!("build argv failed: {e}"));
    let expected_tail = format!(
        "cd {} && exec bash -c {}",
        shell_quote("/srv/my app"),
        shell_quote(cmd)
    );
    let expected: Vec<OsString> = vec![
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        format!("ConnectTimeout={DEFAULT_SSH_CONNECT_TIMEOUT_SECS}").into(),
        "-p".into(),
        "2222".into(),
        "-i".into(),
        "/tmp/id key".into(),
        "--".into(),
        "alice@10.0.0.7".into(),
        expected_tail.into(),
    ];
    assert_eq!(argv, expected, "exact argv mismatch");

    let plain_h = SshHost {
        port: 22,
        username: String::new(),
        identity_file: None,
        ..h.clone()
    };
    let argv2 =
        build_ssh_argv(&plain_h, "/srv", "true").unwrap_or_else(|e| panic!("build argv2: {e}"));
    assert_eq!(argv2[6], OsString::from("--"));
    assert_eq!(argv2[7], OsString::from("10.0.0.7"));
    assert_eq!(argv2.len(), 9);

    for bad_dir in ["~/app", "relative", "/a/../b", "/x\ny"] {
        assert!(
            build_ssh_argv(&h, bad_dir, "true").is_err(),
            "bad remote_dir accepted: {bad_dir}"
        );
    }
    for bad_hostname in ["-oProxyCommand=touch /tmp/x", "host name", "h$(id)"] {
        let bad_h = SshHost {
            hostname: bad_hostname.to_string(),
            ..h.clone()
        };
        assert!(
            build_ssh_argv(&bad_h, "/srv", "true").is_err(),
            "hostile hostname accepted: {bad_hostname}"
        );
    }
    let bad_user = SshHost {
        username: "-oProxyCommand=x".to_string(),
        ..h
    };
    assert!(build_ssh_argv(&bad_user, "/srv", "true").is_err());
}

#[tokio::test]
async fn sh2_transport_fixture_records_exact_argv_and_stdout_and_caps_listing() {
    let tmp = TempDir::new("argv");
    let script = tmp.fixture_script();
    fs::write(tmp.0.join("stdout.txt"), "line-a\nline-b\n").unwrap_or_default();
    let tr = SystemSshTransport::new(&script);
    let h = host();
    let out = tr
        .run_ssh_command(&h, "/srv/app", "echo ok")
        .await
        .unwrap_or_else(|e| panic!("transport run failed: {e}"));
    assert_eq!(out, "line-a\nline-b\n");
    let argv = read_argv_lines(&tmp.0);
    let expected_remote = format!(
        "cd {} && exec bash -c {}",
        shell_quote("/srv/app"),
        shell_quote("echo ok")
    );
    assert_eq!(
        argv,
        vec![
            "-o",
            "BatchMode=yes",
            "-o",
            &format!("ConnectTimeout={DEFAULT_SSH_CONNECT_TIMEOUT_SECS}"),
            "-p",
            "2222",
            "-i",
            "/tmp/id key",
            "--",
            "alice@10.0.0.7",
            expected_remote.as_str(),
        ]
    );

    let many = (0..600)
        .map(|i| format!("entry{i}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(tmp.0.join("stdout.txt"), many).unwrap_or_default();
    let listed = tr
        .list_remote_dir(&h, "/srv/app")
        .await
        .unwrap_or_else(|e| panic!("list failed: {e}"));
    assert_eq!(listed.len(), MAX_REMOTE_DIR_ENTRIES);
    assert_eq!(listed[0], "entry0");
    assert_eq!(listed[MAX_REMOTE_DIR_ENTRIES - 1], "entry499");

    assert!(tr.list_remote_dir(&h, "~/bad").await.is_err());
}

#[tokio::test]
async fn sh2_timeout_kills_hanging_fixture_and_reaps_process() {
    let tmp = TempDir::new("hang");
    let script = tmp.fixture_script();
    fs::write(tmp.0.join("mode"), "hang").unwrap_or_default();
    fs::write(tmp.0.join("pid.on"), "1").unwrap_or_default();
    let tr = SystemSshTransport::new(&script).with_exec_timeout(Duration::from_millis(150));

    let started = tokio::time::Instant::now();
    let err = tr
        .run_ssh_command(&host(), "/srv", "true")
        .await
        .expect_err("hanging fixture must time out");
    assert!(
        matches!(err, SshTransportError::Timeout { .. }),
        "got {err:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "timeout took too long: {:?}",
        started.elapsed()
    );

    let pid_path = tmp.0.join("pid.log");
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut reaped = false;
    while tokio::time::Instant::now() < deadline {
        tick.tick().await;
        if !pid_path.exists() {
            continue;
        }
        let pid_str = fs::read_to_string(&pid_path)
            .unwrap_or_default()
            .trim()
            .to_string();
        if pid_str.is_empty() {
            continue;
        }
        let ps = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid_str])
            .output()
            .unwrap_or_else(|e| panic!("ps failed: {e}"));
        let stat = String::from_utf8_lossy(&ps.stdout).trim().to_string();
        if stat.is_empty() || stat.starts_with('Z') {
            reaped = true;
            break;
        }
    }
    assert!(reaped, "fixture process still alive after timeout kill");

    let src = include_str!("ssh_transport.rs");
    assert!(src.contains("kill_on_drop(true)"));
    assert!(src.contains("BatchMode=yes"));
    assert!(!src.contains("StrictHostKeyChecking=no"));
    let forbidden_wait = concat!("sle", "ep");
    assert!(!src.to_lowercase().contains(forbidden_wait));
}

#[tokio::test]
async fn sh2_auth_failure_and_host_key_errors_map_to_auth_failed() {
    for stderr_text in [
        "Permission denied (publickey,password).",
        "Host key verification failed.",
        "Authentication failed.",
    ] {
        let tmp = TempDir::new("auth");
        let script = tmp.fixture_script();
        fs::write(tmp.0.join("stderr.txt"), stderr_text).unwrap_or_default();
        fs::write(tmp.0.join("exit.code"), "255").unwrap_or_default();
        let tr = SystemSshTransport::new(&script);
        let err = tr
            .run_ssh_command(&host(), "/srv", "true")
            .await
            .expect_err("auth failure must error");
        assert!(
            matches!(err, SshTransportError::AuthFailed { .. }),
            "got {err:?}"
        );
        assert!(err.to_string().len() <= 400);
    }
}

#[tokio::test]
async fn sh2_unreachable_and_remote_exit_codes_and_stderr_bound_mapping() {
    {
        let tmp = TempDir::new("unreach");
        let script = tmp.fixture_script();
        fs::write(
            tmp.0.join("stderr.txt"),
            "ssh: connect to host 10.0.0.9 port 22: Connection refused",
        )
        .unwrap_or_default();
        fs::write(tmp.0.join("exit.code"), "255").unwrap_or_default();
        let tr = SystemSshTransport::new(&script);
        let err = tr
            .run_ssh_command(&host(), "/srv", "true")
            .await
            .expect_err("unreachable must error");
        assert!(
            matches!(err, SshTransportError::Unreachable { .. }),
            "got {err:?}"
        );
    }
    {
        let tmp = TempDir::new("exit127");
        let script = tmp.fixture_script();
        fs::write(
            tmp.0.join("stderr.txt"),
            "bash: no-such-cmd: command not found",
        )
        .unwrap_or_default();
        fs::write(tmp.0.join("exit.code"), "127").unwrap_or_default();
        let tr = SystemSshTransport::new(&script);
        let err = tr
            .run_ssh_command(&host(), "/srv", "no-such-cmd")
            .await
            .expect_err("exit 127 must error");
        assert!(
            matches!(err, SshTransportError::RemoteExit { code: 127, .. }),
            "got {err:?}"
        );
    }
    {
        let tmp = TempDir::new("ctrl");
        let script = tmp.fixture_script();
        let noisy = format!("\u{0007}\u{001b}[31m{}\u{001b}[0m\nline2", "x".repeat(600));
        fs::write(tmp.0.join("stderr.txt"), noisy).unwrap_or_default();
        fs::write(tmp.0.join("exit.code"), "1").unwrap_or_default();
        let tr = SystemSshTransport::new(&script);
        let err = tr
            .run_ssh_command(&host(), "/srv", "false")
            .await
            .expect_err("exit 1 must error");
        match err {
            SshTransportError::RemoteExit { code, detail } => {
                assert_eq!(code, 1);
                assert!(
                    detail.chars().count() <= 300,
                    "detail too long: {}",
                    detail.chars().count()
                );
                assert!(
                    !detail.chars().any(|c| c.is_control()),
                    "control char in detail"
                );
            }
            other => panic!("expected RemoteExit, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn sh2_transport_refuses_invalid_remote_dir_without_spawning_ssh() {
    let tmp = TempDir::new("invaliddir");
    let script = tmp.fixture_script();
    let tr = SystemSshTransport::new(&script);
    for bad in ["~/app", "relative/dir", "/a/../b"] {
        let err = tr
            .run_ssh_command(&host(), bad, "true")
            .await
            .expect_err("invalid remote dir must refuse");
        assert!(
            matches!(err, SshTransportError::InvalidTarget { .. }),
            "got {err:?}"
        );
        assert!(
            !tmp.0.join("argv.log").exists(),
            "ssh fixture was spawned for {bad}"
        );
    }
}

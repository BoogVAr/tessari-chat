//! B5 real PTY integration tests: lifecycle, isolation, signals, background job and 0 orphans.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::jobs::shared_jobs;
use super::terminal_ops::{execute_terminal_tool, TerminalRegistry};

fn temp_dir(tag: &str) -> PathBuf {
    let raw = std::env::temp_dir().join(format!("b5-term-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&raw);
    std::fs::create_dir_all(&raw).expect("create terminal test dir");
    raw.canonicalize().expect("canonical terminal test dir")
}

struct Guard {
    reg: Arc<TerminalRegistry>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.reg.close_all();
    }
}

fn call(
    name: &str,
    args: Value,
    wd: &str,
    owner: &str,
    reg: &Arc<TerminalRegistry>,
) -> Result<String, String> {
    execute_terminal_tool(
        name,
        &args,
        Some(wd),
        &[],
        super::terminal_ops::TerminalCallScope {
            owner: Some(owner.to_string()),
            cancel: None,
        },
        reg,
        &shared_jobs(),
    )
}

fn wait_brief(ms: u64) {
    let m = Mutex::new(());
    let cv = Condvar::new();
    if let Ok(g) = m.lock() {
        if let Ok(done) = cv.wait_timeout(g, Duration::from_millis(ms)) {
            drop(done);
        }
    };
}

fn session_id_from_open(out: &str) -> String {
    assert!(
        out.starts_with("started terminal session "),
        "renderSpawn prefix: {out}"
    );
    let rest = &out["started terminal session ".len()..];
    rest.split_whitespace()
        .next()
        .expect("session id token")
        .to_string()
}

fn shell_pid_from_list(list_out: &str, id: &str) -> String {
    let line = list_out
        .lines()
        .find(|l| l.starts_with(&format!("{id} ")) || l.starts_with(&format!("{id}\t")))
        .or_else(|| list_out.lines().find(|l| l.contains("[shell]")))
        .expect("session line in terminal_list");
    let pos = line.find("pid=").expect("pid field in list line");
    line[pos + 4..]
        .split_whitespace()
        .next()
        .expect("pid digits")
        .to_string()
}

fn ps_alive(pid: &str) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-p", pid])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
fn terminal_real_pty_open_send_read_list_close_and_zero_orphan_ps() {
    let dir = temp_dir("life");
    let wd = dir.to_str().expect("utf8").to_string();
    let reg = Arc::new(TerminalRegistry::new());
    let _guard = Guard {
        reg: Arc::clone(&reg),
    };

    let opened = call(
        "terminal_open",
        json!({"type":"shell","name":"main"}),
        &wd,
        "u1",
        &reg,
    )
    .expect("terminal_open ok");
    let id = session_id_from_open(&opened);
    assert!(opened.contains(&format!(
        "started terminal session {id} (main) [type: shell]\n"
    )));

    let listed = call("terminal_list", json!({}), &wd, "u1", &reg).expect("list ok");
    assert!(
        listed.contains(&format!("{id} (main) [shell] running pid=")),
        "renderList line exact shape: {listed}"
    );
    let pid_str = shell_pid_from_list(&listed, &id);
    assert!(ps_alive(&pid_str), "shell pid alive while running");

    let sent = call(
        "terminal_send",
        json!({"sessionId": id, "text": "printf 'MARKER_%s\\n' 4242"}),
        &wd,
        "u1",
        &reg,
    )
    .expect("terminal_send ok");
    assert!(
        sent.contains("MARKER_4242"),
        "command output in viewport: {sent}"
    );
    assert!(
        sent.contains("\n[wait: ") && sent.ends_with("\n[session: running]"),
        "renderSend status lines: {sent}"
    );

    let read_out =
        call("terminal_read", json!({"sessionId": id}), &wd, "u1", &reg).expect("terminal_read ok");
    assert!(read_out.contains("MARKER_4242"), "retained output readable");
    assert!(
        read_out.contains("\n[lines: 0-") && read_out.contains(" of "),
        "lines footer: {read_out}"
    );

    let empty_page = call(
        "terminal_read",
        json!({"sessionId": id, "offset": 999_999, "count": 10}),
        &wd,
        "u1",
        &reg,
    )
    .expect("offset beyond total ok");
    assert!(
        empty_page.starts_with("(no retained output)\n[lines: 999999-999999 of "),
        "beyond offset renders empty page with dsh lineBegin=offset: {empty_page}"
    );

    assert_eq!(
        call(
            "terminal_read",
            json!({"sessionId": id, "offset": -1}),
            &wd,
            "u1",
            &reg
        ),
        Err("PTY read offset must be a non-negative safe integer".to_string())
    );
    assert_eq!(
        call(
            "terminal_read",
            json!({"sessionId": id, "count": 0}),
            &wd,
            "u1",
            &reg
        ),
        Err("PTY read count must be a positive safe integer".to_string())
    );

    let closed =
        call("terminal_close", json!({"sessionId": id}), &wd, "u1", &reg).expect("close ok");
    assert_eq!(closed, format!("closed terminal session {id}"));

    for _ in 0..50 {
        if !ps_alive(&pid_str) {
            break;
        }
        wait_brief(20);
    }
    assert!(
        !ps_alive(&pid_str),
        "shell process reaped and absent from ps after close"
    );

    assert_eq!(
        call("terminal_read", json!({"sessionId": id}), &wd, "u1", &reg),
        Err(format!("unknown PTY session {id}"))
    );
    assert_eq!(
        call("terminal_list", json!({}), &wd, "u1", &reg).expect("empty list ok"),
        "(no terminal sessions)"
    );
}

#[test]
fn terminal_owner_isolation_active_send_and_registry_error_strings() {
    let dir = temp_dir("owner");
    let wd = dir.to_str().expect("utf8").to_string();
    let reg = Arc::new(TerminalRegistry::new());
    let _guard = Guard {
        reg: Arc::clone(&reg),
    };

    let a = call(
        "terminal_open",
        json!({"type":"shell","name":"dup"}),
        &wd,
        "alice",
        &reg,
    )
    .expect("alice open");
    let aid = session_id_from_open(&a);
    assert_eq!(
        call(
            "terminal_open",
            json!({"type":"shell","name":"dup"}),
            &wd,
            "alice",
            &reg
        ),
        Err("PTY session name \"dup\" already exists for this owner".to_string())
    );
    let b = call(
        "terminal_open",
        json!({"type":"shell","name":"dup"}),
        &wd,
        "bob",
        &reg,
    )
    .expect("bob open allowed with same local name");
    let bid = session_id_from_open(&b);

    assert_eq!(
        call("terminal_read", json!({"sessionId": aid}), &wd, "bob", &reg),
        Err(format!("PTY session {aid} belongs to another agent"))
    );
    let bob_list = call("terminal_list", json!({}), &wd, "bob", &reg).expect("bob list");
    assert!(bob_list.contains(&bid) && !bob_list.contains(&format!("{aid} ")));

    assert_eq!(
        call(
            "terminal_send",
            json!({"sessionId":"pty-999999","text":"x"}),
            &wd,
            "alice",
            &reg
        ),
        Err("unknown PTY session pty-999999".to_string())
    );
    assert_eq!(
        call(
            "terminal_send",
            json!({"sessionId":"","text":"x"}),
            &wd,
            "alice",
            &reg
        ),
        Err("sessionId must be a non-empty string".to_string())
    );
    assert_eq!(
        call("terminal_open", json!({"type":""}), &wd, "alice", &reg),
        Err("type must be a non-empty string".to_string())
    );
    assert_eq!(
        call("terminal_open", json!({"type":"tmux"}), &wd, "alice", &reg),
        Err("no PTY backend registered for \"tmux\"".to_string())
    );
    assert_eq!(
        call(
            "terminal_open",
            json!({"type":"shell","name":""}),
            &wd,
            "alice",
            &reg
        ),
        Err("PTY session name must be non-empty".to_string())
    );

    let bg = call(
        "terminal_send",
        json!({"sessionId": aid, "text": "echo BG_DONE_77", "run_in_background": true}),
        &wd,
        "alice",
        &reg,
    )
    .expect("background send accepted");
    assert!(
        bg.starts_with("started background job "),
        "background ack: {bg}"
    );
    let job_id = bg["started background job ".len()..].trim().to_string();

    assert_eq!(
        call(
            "terminal_send",
            json!({"sessionId": aid, "text": "x"}),
            &wd,
            "alice",
            &reg
        ),
        Err(format!("PTY session {aid} already has an active send"))
    );

    let jobs = shared_jobs();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut saw_marker = false;
    while Instant::now() < deadline {
        if let Ok((delta, _, _)) = jobs.read(&job_id, Some("alice")) {
            if delta.contains("BG_DONE_77") {
                saw_marker = true;
            }
        }
        if saw_marker && jobs.is_terminal_now(&job_id) {
            break;
        }
        wait_brief(30);
    }
    assert!(
        saw_marker,
        "job_output read delivered background terminal output"
    );
    assert!(
        jobs.is_terminal_now(&job_id),
        "background send settled after echo"
    );
}

#[test]
fn terminal_signal_sigint_and_shell_sigkill_refusal() {
    let dir = temp_dir("sig");
    let wd = dir.to_str().expect("utf8").to_string();
    let reg = Arc::new(TerminalRegistry::new());
    let _guard = Guard {
        reg: Arc::clone(&reg),
    };

    let opened =
        call("terminal_open", json!({"type":"shell"}), &wd, "u2", &reg).expect("open signal shell");
    let id = session_id_from_open(&opened);

    let bg = call(
        "terminal_send",
        json!({"sessionId": id, "text": "yes > /dev/null", "run_in_background": true}),
        &wd,
        "u2",
        &reg,
    )
    .expect("start yes in background send");
    assert!(bg.starts_with("started background job "));
    let job_id = bg["started background job ".len()..].trim().to_string();

    let mut delivered_sigint = false;
    for _ in 0..80 {
        let hit = call(
            "terminal_signal",
            json!({"sessionId": id, "signal": "SIGINT"}),
            &wd,
            "u2",
            &reg,
        )
        .ok()
        .map(|text| text.starts_with("delivered SIGINT to foreground process group "))
        .unwrap_or(false);
        if hit {
            delivered_sigint = true;
            break;
        }
        wait_brief(25);
    }
    assert!(
        delivered_sigint,
        "SIGINT delivered to foreground process group"
    );

    let mut refused_shell_sigkill = false;
    for _ in 0..40 {
        match call("terminal_signal", json!({"sessionId": id, "signal": "SIGKILL"}), &wd, "u2", &reg) {
            Err(e) if e == "refusing to SIGKILL the terminal shell; terminate the terminal session instead" => {
                refused_shell_sigkill = true;
                break;
            }
            _ => wait_brief(25),
        }
    }
    assert!(
        refused_shell_sigkill,
        "shell-targeted SIGKILL refused with exact dsh message"
    );

    let jobs = shared_jobs();
    if !jobs.is_terminal_now(&job_id) {
        let _ = jobs.kill(&job_id, Some("u2"), Some("test cleanup".to_string()));
    }
    let closed = call("terminal_close", json!({"sessionId": id}), &wd, "u2", &reg)
        .expect("close after signals");
    assert_eq!(closed, format!("closed terminal session {id}"));
}

#[test]
fn b5_terminal_exit_helper_body() {
    if std::env::var("B5_EXIT_HELPER").as_deref() != Ok("1") {
        return;
    }
    let dir = std::env::var("B5_EXIT_WD").expect("helper wd");
    let opened = super::execute_tool(
        "terminal_open",
        r#"{"type":"shell","name":"exitprobe"}"#,
        Some(&dir),
    )
    .expect("helper terminal_open");
    assert!(opened.starts_with("started terminal session "), "{opened}");
    let list = super::execute_tool("terminal_list", "{}", Some(&dir)).expect("helper list");
    let line = list
        .lines()
        .find(|l| l.contains("exitprobe"))
        .expect("exitprobe line in list");
    assert!(
        line.contains(" running "),
        "shell running in helper before exit: {line}"
    );
    let pos = line.find("pid=").expect("pid in line");
    let pid = line[pos + 4..]
        .split_whitespace()
        .next()
        .expect("pid digits")
        .to_string();
    let pidfile = std::env::var("B5_EXIT_PIDFILE").expect("helper pidfile");
    std::fs::write(&pidfile, pid).expect("write pidfile before exit");
    std::process::exit(0);
}

#[test]
fn terminal_process_exit_closes_master_and_kernel_sighups_shell() {
    let dir = temp_dir("exit");
    let wd = dir.to_str().expect("utf8").to_string();
    let pidfile = dir.join("shell.pid");
    let exe = std::env::current_exe().expect("current test binary path");
    let out = std::process::Command::new(exe)
        .args([
            "tools::b5_terminal_tests::b5_terminal_exit_helper_body",
            "--exact",
            "--nocapture",
        ])
        .env("B5_EXIT_HELPER", "1")
        .env("B5_EXIT_WD", &wd)
        .env("B5_EXIT_PIDFILE", &pidfile)
        .output()
        .expect("run child test binary helper");
    assert!(
        out.status.success(),
        "helper exited cleanly: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let pid_str = std::fs::read_to_string(&pidfile)
        .expect("read shell pid file")
        .trim()
        .to_string();
    assert!(
        pid_str.parse::<u32>().is_ok_and(|n| n > 0),
        "numeric shell pid"
    );
    for _ in 0..100 {
        if !ps_alive(&pid_str) {
            break;
        }
        wait_brief(30);
    }
    assert!(
        !ps_alive(&pid_str),
        "closing master fd on process exit delivers SIGHUP and reaps shell without orphan"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

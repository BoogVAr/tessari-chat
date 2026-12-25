//! Regression tests for PTY teardown across all job-control groups of the session.

use std::collections::BTreeSet;
use std::os::raw::c_int;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use std::sync::Arc;

use super::pty_driver::{is_session_member, is_valid_sweep_target, signal_group_kill};
use super::terminal_session::{spawn_terminal_session, TerminalSession};

const SIGKILL: c_int = 9;

unsafe extern "C" {
    fn getsid(pid: i32) -> c_int;
    fn getpgid(pid: i32) -> c_int;
    fn kill(pid: i32, sig: c_int) -> c_int;
}

fn temp_dir(tag: &str) -> PathBuf {
    let raw = std::env::temp_dir().join(format!("pty-sess-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&raw);
    std::fs::create_dir_all(&raw).expect("create session test dir");
    raw.canonicalize().expect("canonical session test dir")
}

fn wait_brief(ms: u64) {
    let m = Mutex::new(());
    let cv = Condvar::new();
    if let Ok(g) = m.lock() {
        let _ = cv.wait_timeout(g, Duration::from_millis(ms));
    };
}

fn session_processes(sid: i32) -> Vec<(i32, i32)> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-Ao", "pid=,stat="])
        .output()
        .expect("run ps for session processes");
    let text = String::from_utf8_lossy(&out.stdout);
    let mut found = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(pid_str) = parts.next() else {
            continue;
        };
        let stat = parts.next().unwrap_or("");
        if stat.starts_with('Z') {
            continue;
        }
        let Ok(pid) = pid_str.parse::<i32>() else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        // SAFETY: getsid/getpgid are read-only syscalls on an integer pid.
        let (pgid_of, sid_of) = unsafe { (getpgid(pid), getsid(pid)) };
        if sid_of == sid {
            found.push((pid, pgid_of));
        }
    }
    found.sort_unstable();
    found
}

fn kill_session_leftovers(sid: i32) {
    for (pid, pgid) in session_processes(sid) {
        if pgid > 0 {
            let _ = signal_group_kill(pgid);
        }
        // SAFETY: pid belongs to the test-owned terminal session sid (never own session).
        unsafe { kill(pid, SIGKILL) };
    }
}

struct SessionCleanup {
    sid: i32,
}

impl Drop for SessionCleanup {
    fn drop(&mut self) {
        kill_session_leftovers(self.sid);
    }
}

struct OpenSessionGuard {
    session: Arc<TerminalSession>,
}

impl Drop for OpenSessionGuard {
    fn drop(&mut self) {
        let _ = self.session.close_and_reap();
    }
}

#[test]
fn session_member_predicate_matches_only_target_session() {
    assert!(is_session_member(154, 8622, 159, 154, false));
    assert!(is_session_member(154, 8622, 154, 154, false));
    assert!(!is_session_member(154, 8622, 160, 155, false));
    assert!(!is_session_member(154, 8622, 8619, 8622, false));
    assert!(!is_session_member(154, 8622, 159, 154, true));
    assert!(!is_session_member(154, 8622, 1, 154, false));
}

#[test]
fn session_sweep_target_guard_rejects_own_and_launchd_sessions() {
    assert!(is_valid_sweep_target(154, 8622));
    assert!(!is_valid_sweep_target(8622, 8622));
    assert!(!is_valid_sweep_target(0, 8622));
    assert!(!is_valid_sweep_target(1, 8622));
    assert!(!is_valid_sweep_target(-5, 8622));
    assert!(!is_valid_sweep_target(154, -1));
    assert!(!is_valid_sweep_target(154, 0));
}

#[test]
fn terminal_close_kills_session_job_control_groups() {
    // SAFETY: getsid(0) queries the calling process's own session id.
    let own_sid = unsafe { getsid(0) };
    let dir = temp_dir("jobs");
    let session = spawn_terminal_session(
        "tsess-getsid".to_string(),
        Some("tester".to_string()),
        None,
        "shell".to_string(),
        &dir,
    )
    .expect("spawn PTY shell session");
    let shell_pid = i32::try_from(session.pid).expect("shell pid fits i32");
    assert_ne!(own_sid, shell_pid, "shell must have its own session");
    let cleanup = SessionCleanup { sid: shell_pid };

    session
        .run_claimed_send("( tail -f /dev/null ) &", true, false, None, None)
        .expect("start background subshell job");

    let mut members = Vec::new();
    let setup_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < setup_deadline {
        members = session_processes(shell_pid);
        if members
            .iter()
            .any(|(pid, pgid)| *pid != shell_pid && *pgid != shell_pid)
        {
            break;
        }
        wait_brief(25);
    }
    let extra_groups: BTreeSet<i32> = members
        .iter()
        .filter(|(pid, pgid)| *pid != shell_pid && *pgid != shell_pid)
        .map(|(_, pgid)| *pgid)
        .collect();
    assert!(
        !extra_groups.is_empty(),
        "expected background job-control group separate from shell pgid {shell_pid}, got {members:?}"
    );

    assert!(session.close_and_reap(), "close_and_reap closed session");
    let mut remaining = session_processes(shell_pid);
    let close_deadline = Instant::now() + Duration::from_secs(3);
    while !remaining.is_empty() && Instant::now() < close_deadline {
        wait_brief(50);
        remaining = session_processes(shell_pid);
    }
    drop(cleanup);
    assert!(
        remaining.is_empty(),
        "session {shell_pid} still has live processes after close: {remaining:?}"
    );
}

#[test]
fn own_session_is_never_targeted_by_session_sweep() {
    // SAFETY: getsid(0) queries the calling process's own session id.
    let own_sid = unsafe { getsid(0) };
    assert!(own_sid > 1);
    assert_eq!(super::pty_driver::signal_session_term(own_sid), 0);
    assert_eq!(super::pty_driver::signal_session_kill(own_sid), 0);
    assert_eq!(super::pty_driver::signal_session_term(0), 0);
    assert_eq!(super::pty_driver::signal_session_kill(1), 0);
}

#[test]
fn terminal_close_spares_processes_outside_target_session() {
    let dir = temp_dir("bystander");
    let target = spawn_terminal_session(
        "tsess-target".to_string(),
        Some("tester".to_string()),
        None,
        "shell".to_string(),
        &dir,
    )
    .expect("spawn target PTY shell");
    let bystander = spawn_terminal_session(
        "tsess-bystander".to_string(),
        Some("tester".to_string()),
        None,
        "shell".to_string(),
        &dir,
    )
    .expect("spawn bystander PTY shell");
    let bystander_pid = i32::try_from(bystander.pid).expect("bystander pid fits i32");
    let target_guard = OpenSessionGuard {
        session: Arc::clone(&target),
    };
    let bystander_guard = OpenSessionGuard {
        session: Arc::clone(&bystander),
    };

    assert!(target.close_and_reap(), "target close_and_reap succeeded");

    // SAFETY: getsid queries read-only session ids on the still-open bystander pid.
    let bystander_sid = unsafe { getsid(bystander_pid) };
    assert_eq!(bystander_sid, bystander_pid, "bystander shell still alive");
    assert!(matches!(
        bystander.status(),
        super::terminal_types::SessionStatus::Running
    ));
    drop(target_guard);
    drop(bystander_guard);
}

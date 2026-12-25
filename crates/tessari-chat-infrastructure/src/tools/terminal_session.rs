//! Live PTY terminal session lifecycle and settle loop.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use super::jobs::JobRegistry;
use super::pty_driver::{
    foreground_pgid, session_member_count, signal_group_kill, signal_group_raw, signal_group_term,
    signal_session_kill, signal_session_term, spawn_shell_pty,
};
use super::terminal_buf::{build_outcome, trim_scrollback, BgSendJob, PtyState, SendOutcome};
use super::terminal_types::{signal_name, SessionStatus, TermSummary};

const POLL_MS: u64 = 50;
const CANCEL_GRACE_MS: u128 = 1_500;

pub struct TerminalSession {
    pub id: String,
    pub name: Option<String>,
    pub kind_type: String,
    pub owner: Option<String>,
    pub pid: u32,
    pub motd: String,
    master: Arc<File>,
    master_fd: i32,
    child: Arc<Mutex<Child>>,
    state: Mutex<PtyState>,
    cv: Condvar,
}

struct ActiveSendGuard<'a> {
    session: &'a TerminalSession,
}

impl Drop for ActiveSendGuard<'_> {
    fn drop(&mut self) {
        self.session.release_send();
    }
}

fn pg_num(pid: u32) -> i32 {
    i32::try_from(pid).unwrap_or(-1)
}

fn status_from_exit(status: &ExitStatus) -> SessionStatus {
    SessionStatus::Exited {
        code: status.code(),
        signal: status.signal().map(signal_name),
    }
}

pub fn spawn_terminal_session(
    id: String,
    owner: Option<String>,
    name: Option<String>,
    kind_type: String,
    cwd: &Path,
) -> Result<Arc<TerminalSession>, String> {
    let pty = spawn_shell_pty(cwd)?;
    let master_fd = pty.master.as_raw_fd();
    let mut session = Arc::new(TerminalSession {
        id,
        name,
        kind_type,
        owner,
        pid: pty.pid,
        motd: String::new(),
        master: pty.master,
        master_fd,
        child: pty.child,
        state: Mutex::new(PtyState::default()),
        cv: Condvar::new(),
    });

    let weak: Weak<TerminalSession> = Arc::downgrade(&session);
    let mut reader_file = session
        .master
        .try_clone()
        .map_err(|e| format!("pty reader clone failed: {e}"))?;
    // bgv-allow(raw-thread-spawn): one owned PTY master reader thread per terminal session feeding bounded scrollback and waking Condvar waiters.
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match reader_file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let Some(s) = weak.upgrade() else {
                        break;
                    };
                    {
                        let mut st = s.lock_state();
                        st.buf.extend_from_slice(&chunk[..n]);
                        st.total_pushed = st
                            .total_pushed
                            .saturating_add(u64::try_from(n).unwrap_or(0));
                        trim_scrollback(&mut st);
                        st.last_output = Instant::now();
                    }
                    s.cv.notify_all();
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });

    let outcome = match session.run_claimed_send("", false, true, None, None) {
        Ok(o) => o,
        Err(e) => {
            let _ = session.close_and_reap();
            return Err(e);
        }
    };
    if outcome.wait_reason == "session_exit" || outcome.wait_reason == "timeout" {
        let _ = session.close_and_reap();
        return Err(if outcome.wait_reason == "session_exit" {
            "PTY shell exited during startup".to_string()
        } else {
            "PTY shell did not reach readiness before startup timeout".to_string()
        });
    }
    if let Some(inner) = Arc::get_mut(&mut session) {
        inner.motd = outcome.viewport;
    }
    Ok(session)
}

impl TerminalSession {
    pub fn state_snapshot(&self) -> (String, bool) {
        let st = self.lock_state();
        (String::from_utf8_lossy(&st.buf).into_owned(), st.truncated)
    }

    pub fn master_fd(&self) -> i32 {
        self.master_fd
    }

    fn lock_state(&self) -> MutexGuard<'_, PtyState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn is_closing(&self) -> bool {
        self.lock_state().closing
    }

    pub fn poll_exit(&self) {
        let found = {
            let Ok(mut child) = self.child.lock() else {
                return;
            };
            child.try_wait().ok().flatten()
        };
        if let Some(exit) = found {
            let mut st = self.lock_state();
            if st.exited.is_none() {
                st.exited = Some(status_from_exit(&exit));
            }
            drop(st);
            self.cv.notify_all();
        }
    }

    pub fn status(&self) -> SessionStatus {
        self.poll_exit();
        let st = self.lock_state();
        st.exited.clone().unwrap_or(SessionStatus::Running)
    }

    pub fn summary(&self) -> TermSummary {
        TermSummary {
            session_id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind_type.clone(),
            status: self.status(),
            pid: Some(self.pid),
        }
    }

    pub fn begin_send(&self) -> Result<(), String> {
        self.poll_exit();
        let mut st = self.lock_state();
        if st.closing {
            return Err(format!("PTY session {} is closing", self.id));
        }
        if st.exited.is_some() {
            return Err("PTY session has exited".to_string());
        }
        if st.active_send {
            return Err(format!(
                "PTY session {} already has an active send",
                self.id
            ));
        }
        st.active_send = true;
        Ok(())
    }

    pub fn release_send(&self) {
        self.lock_state().active_send = false;
        self.cv.notify_all();
    }

    pub fn run_claimed_send(
        &self,
        text: &str,
        submit: bool,
        startup: bool,
        bg: Option<BgSendJob>,
        cancel_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<SendOutcome, String> {
        {
            let mut st = self.lock_state();
            st.active_send = true;
        }
        let _guard = ActiveSendGuard { session: self };
        let started = Instant::now();
        let start_cursor = self.lock_state().total_pushed;
        let mut job_cursor = start_cursor;
        let payload = format!("{text}{}", if submit { "\r" } else { "" });
        if !payload.is_empty() {
            (&*self.master)
                .write_all(payload.as_bytes())
                .map_err(|e| e.to_string())?;
        }

        let mut cancel_at: Option<Instant> = None;
        loop {
            self.poll_exit();
            let job_cancel = bg
                .as_ref()
                .and_then(|b| b.jobs.cancel_flag(&b.job_id))
                .map(|flag| flag.load(Ordering::SeqCst))
                .unwrap_or(false);
            let ext_cancel = cancel_flag
                .as_ref()
                .map(|flag| flag.load(Ordering::SeqCst))
                .unwrap_or(false);
            let cancel_requested = job_cancel || ext_cancel;
            if cancel_requested && cancel_at.is_none() {
                cancel_at = Some(Instant::now());
                let fg = foreground_pgid(self.master_fd).unwrap_or_else(|| pg_num(self.pid));
                let _ = signal_group_raw(fg, 2);
            }

            let (exited, closing, last_output, slice_start_abs, slice) = {
                let st = self.lock_state();
                let rel = start_cursor.saturating_sub(st.dropped_bytes);
                let idx = usize::try_from(rel).unwrap_or(0).min(st.buf.len());
                let idx_u64 = u64::try_from(idx).unwrap_or(0);
                let start_abs = st.dropped_bytes.saturating_add(idx_u64);
                (
                    st.exited.clone(),
                    st.closing,
                    st.last_output,
                    start_abs,
                    st.buf[idx..].to_vec(),
                )
            };

            if let Some(b) = &bg {
                let push_from_abs = job_cursor.max(slice_start_abs);
                let rel = push_from_abs.saturating_sub(slice_start_abs);
                let from = usize::try_from(rel).unwrap_or(0).min(slice.len());
                if from < slice.len() {
                    b.jobs.push_output(&b.job_id, false, &slice[from..]);
                    job_cursor =
                        slice_start_abs.saturating_add(u64::try_from(slice.len()).unwrap_or(0));
                }
            }

            if let Some(st) = exited {
                return Ok(build_outcome(&slice, "session_exit", st, cancel_requested));
            }

            let idle_ms = last_output.elapsed().as_millis();
            let elapsed_ms = started.elapsed().as_millis();
            let tail = String::from_utf8_lossy(&slice);
            let last_line: String = tail
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .chars()
                .rev()
                .take(24)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            let is_prompt = last_line.ends_with("$ ") || last_line.ends_with("# ");
            let fg = foreground_pgid(self.master_fd);
            let shell_pg = pg_num(self.pid);

            let mut reason: Option<&str> = None;
            let prompt_return = is_prompt && idle_ms >= u128::from(POLL_MS) && fg == Some(shell_pg);
            let fg_stdin_wait = !startup
                && !is_prompt
                && elapsed_ms >= 150
                && idle_ms >= 300
                && fg.is_some()
                && fg != Some(shell_pg);
            if prompt_return || fg_stdin_wait {
                reason = Some("stdin_read");
            } else {
                let idle_limit = if is_prompt { 3_500 } else { 3_000 };
                if closing || idle_ms >= idle_limit {
                    reason = Some("inferred_idle");
                } else if elapsed_ms >= 30_000 {
                    reason = Some("timeout");
                }
            }
            if startup && elapsed_ms >= 5_000 && reason.is_none() {
                reason = Some("timeout");
            }
            if cancel_at
                .map(|t| t.elapsed().as_millis() >= CANCEL_GRACE_MS)
                .unwrap_or(false)
                && reason.is_none()
            {
                reason = Some("inferred_idle");
            }
            if let Some(r) = reason {
                return Ok(build_outcome(&slice, r, self.status(), cancel_requested));
            }

            let st = self.lock_state();
            let (next, _) = self
                .cv
                .wait_timeout(st, Duration::from_millis(POLL_MS))
                .unwrap_or_else(|e| e.into_inner());
            drop(next);
        }
    }

    pub fn close_and_reap(&self) -> bool {
        {
            let mut st = self.lock_state();
            if st.closing {
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    if st.terminated || Instant::now() >= deadline {
                        drop(st);
                        break;
                    }
                    let (next, _) = self
                        .cv
                        .wait_timeout(st, Duration::from_millis(50))
                        .unwrap_or_else(|e| e.into_inner());
                    st = next;
                }
                return false;
            }
            st.closing = true;
        }
        self.cv.notify_all();

        let sid = pg_num(self.pid);
        let pg = sid;
        let fg = foreground_pgid(self.master_fd);
        signal_session_term(sid);
        let _ = signal_group_term(pg);
        if let Some(f) = fg.filter(|f| *f != pg) {
            let _ = signal_group_term(f);
        }
        self.wait_reaped_for(Duration::from_millis(250));
        if !self.is_reaped() {
            let _ = signal_group_kill(pg);
            if let Some(f) = fg.filter(|f| *f != pg) {
                let _ = signal_group_kill(f);
            }
        }
        signal_session_kill(sid);
        if !self.is_reaped() {
            if let Ok(mut c) = self.child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        let drain_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < drain_deadline && session_member_count(sid) > 0 {
            signal_session_kill(sid);
            let st = self.lock_state();
            let (next, _) = self
                .cv
                .wait_timeout(st, Duration::from_millis(25))
                .unwrap_or_else(|e| e.into_inner());
            drop(next);
        }
        self.lock_state().terminated = true;
        self.cv.notify_all();
        true
    }

    fn is_reaped(&self) -> bool {
        self.child
            .lock()
            .ok()
            .and_then(|mut c| c.try_wait().ok().flatten())
            .is_some()
    }

    fn wait_reaped_for(&self, dur: Duration) {
        let deadline = Instant::now() + dur;
        while Instant::now() < deadline && !self.is_reaped() {
            self.poll_exit();
            let st = self.lock_state();
            let (next, _) = self
                .cv
                .wait_timeout(st, Duration::from_millis(25))
                .unwrap_or_else(|e| e.into_inner());
            drop(next);
        }
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        if !self.is_closing() {
            signal_session_kill(pg_num(self.pid));
        }
        if let Ok(mut c) = self.child.lock() {
            if matches!(c.try_wait(), Ok(None)) {
                let _ = c.kill();
            }
        }
        let _ = signal_group_kill(pg_num(self.pid));
    }
}

pub fn settle_bg_job(jobs: &JobRegistry, job_id: &str, out: &super::terminal_buf::SendOutcome) {
    use super::jobs::JobStatus;
    use super::terminal_buf::send_detail;
    let status = if out.cancelled {
        JobStatus::Killed
    } else {
        JobStatus::Completed
    };
    jobs.settle_external(job_id, status, Some(send_detail(out)));
}

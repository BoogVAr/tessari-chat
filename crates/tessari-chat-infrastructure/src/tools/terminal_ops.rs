//! Persistent terminal tool registry and the six `terminal_*` handlers (dsh parity).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde_json::Value;

use super::args_validate::validate_tool_args;
use super::jobs::{JobRecord, JobRegistry, JobStatus};
use super::pty_driver::{foreground_pgid, signal_group_raw};
use super::sandbox::resolve_write_inside;
use super::terminal_schemas::terminal_schema_and_order;
use super::terminal_session::{spawn_terminal_session, TerminalSession};
use super::terminal_types::{
    bound_terminal_text, read_page, render_list, render_read, render_send, render_spawn,
    signal_number, MAX_READ_BYTES, MAX_RESULT_BYTES,
};

pub struct TerminalRegistry {
    sessions: Mutex<Vec<Arc<TerminalSession>>>,
    next_id: AtomicU64,
}

impl Default for TerminalRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TerminalRegistry {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(0),
        }
    }

    fn lock_sessions(&self) -> MutexGuard<'_, Vec<Arc<TerminalSession>>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn close_all(&self) {
        let all: Vec<Arc<TerminalSession>> = {
            let mut g = self.lock_sessions();
            std::mem::take(&mut *g)
        };
        for s in all {
            let _ = s.close_and_reap();
        }
    }

    /// Closes and removes all live sessions belonging to one owner (used for child teardown).
    pub fn close_owner(&self, owner: Option<&str>) {
        let owned: Vec<Arc<TerminalSession>> = {
            let g = self.lock_sessions();
            g.iter()
                .filter(|s| s.owner.as_deref() == owner)
                .cloned()
                .collect()
        };
        for s in owned {
            let _ = s.close_and_reap();
        }
        self.lock_sessions().retain(|s| s.owner.as_deref() != owner);
    }

    fn expect_owned(&self, owner: Option<&str>, id: &str) -> Result<Arc<TerminalSession>, String> {
        let sessions = self.lock_sessions();
        let found = sessions
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or_else(|| format!("unknown PTY session {id}"))?;
        if found.owner.as_deref() != owner {
            return Err(format!("PTY session {id} belongs to another agent"));
        }
        Ok(found)
    }

    fn open_terminal(
        &self,
        args: &Value,
        working_dir: Option<&str>,
        roots: &[PathBuf],
        owner: Option<&str>,
    ) -> Result<String, String> {
        validate_terminal_args("terminal_open", args)?;
        let kind_type = args.get("type").and_then(Value::as_str).unwrap_or("");
        if kind_type.is_empty() {
            return Err("type must be a non-empty string".to_string());
        }
        if kind_type != "shell" {
            return Err(format!("no PTY backend registered for \"{kind_type}\""));
        }
        let name = args.get("name").and_then(Value::as_str);
        if matches!(name, Some(n) if n.is_empty()) {
            return Err("PTY session name must be non-empty".to_string());
        }
        let base = roots
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from(working_dir.unwrap_or(".")));
        let cwd = match args.get("cwd").and_then(Value::as_str) {
            Some(raw) if !raw.trim().is_empty() => resolve_write_inside(roots, raw)?,
            _ => base,
        };
        if !cwd.is_dir() {
            return Err(format!("cwd is not a directory: {}", cwd.display()));
        }
        let owner_key = owner.or(working_dir).map(str::to_string);
        {
            let sessions = self.lock_sessions();
            if name.is_some()
                && sessions
                    .iter()
                    .any(|s| s.owner == owner_key && s.name.as_deref() == name)
            {
                let n = name.unwrap_or("");
                return Err(format!(
                    "PTY session name \"{n}\" already exists for this owner"
                ));
            }
        }
        let n = self
            .next_id
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        let id = format!("pty-{n}");
        let session = spawn_terminal_session(
            id,
            owner_key,
            name.map(str::to_string),
            kind_type.to_string(),
            Path::new(&cwd),
        )?;
        let out = render_spawn(
            &session.id,
            session.name.as_deref(),
            &session.kind_type,
            &session.motd,
            MAX_RESULT_BYTES,
        );
        self.lock_sessions().push(session);
        Ok(bound_terminal_text(&out, MAX_RESULT_BYTES))
    }

    fn close_terminal(&self, owner: Option<&str>, id: &str) -> Result<bool, String> {
        let session = self.expect_owned(owner, id)?;
        let was_first = session.close_and_reap();
        if was_first {
            self.lock_sessions().retain(|s| s.id != id);
        }
        Ok(was_first)
    }
}

impl Drop for TerminalRegistry {
    fn drop(&mut self) {
        self.close_all();
    }
}

pub fn default_terminal_registry() -> Arc<TerminalRegistry> {
    static REG: OnceLock<Arc<TerminalRegistry>> = OnceLock::new();
    Arc::clone(REG.get_or_init(|| Arc::new(TerminalRegistry::new())))
}

fn validate_terminal_args(tool: &str, args: &Value) -> Result<(), String> {
    if let Some((json_str, order)) = terminal_schema_and_order(tool) {
        let val: Value = serde_json::from_str(json_str)
            .map_err(|e| format!("internal terminal schema error: {e}"))?;
        validate_tool_args(&val, args, order, None)
    } else {
        Err(format!("unknown terminal tool: {tool}"))
    }
}

fn session_id_arg(args: &Value) -> Result<String, String> {
    let s = args.get("sessionId").and_then(Value::as_str).unwrap_or("");
    if s.is_empty() {
        return Err("sessionId must be a non-empty string".to_string());
    }
    Ok(s.to_string())
}

#[derive(Clone)]
pub struct TerminalCallScope {
    pub owner: Option<String>,
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

pub fn execute_terminal_tool(
    name: &str,
    args: &Value,
    working_dir: Option<&str>,
    roots: &[PathBuf],
    scope: TerminalCallScope,
    registry: &Arc<TerminalRegistry>,
    jobs: &Arc<JobRegistry>,
) -> Result<String, String> {
    let owner = scope.owner.as_deref();
    let cancel = scope.cancel;
    if name == "terminal_open" {
        return registry.open_terminal(args, working_dir, roots, owner);
    }
    if !name.starts_with("terminal_") {
        return Err(format!("unknown terminal tool: {name}"));
    }
    validate_terminal_args(name, args)?;
    let owner_key = owner.or(working_dir);
    if name == "terminal_list" {
        let sessions = registry.lock_sessions();
        let mut items = Vec::new();
        for s in sessions.iter().filter(|s| s.owner.as_deref() == owner_key) {
            items.push(s.summary());
        }
        drop(sessions);
        return Ok(bound_terminal_text(
            &render_list(&items, MAX_RESULT_BYTES),
            MAX_RESULT_BYTES,
        ));
    }
    let sid = session_id_arg(args)?;
    match name {
        "terminal_close" => {
            let closed = registry.close_terminal(owner_key, &sid)?;
            let text = if closed {
                format!("closed terminal session {sid}")
            } else {
                format!("terminal session {sid} was already closing")
            };
            Ok(bound_terminal_text(&text, MAX_RESULT_BYTES))
        }
        _ => {
            let session = registry.expect_owned(owner_key, &sid)?;
            match name {
                "terminal_read" => {
                    let (text, scroll_trunc) = session.state_snapshot();
                    let page = read_page(
                        &text,
                        args.get("offset").and_then(Value::as_f64),
                        args.get("count").and_then(Value::as_f64),
                        scroll_trunc,
                        MAX_READ_BYTES,
                    )?;
                    Ok(bound_terminal_text(
                        &render_read(
                            &page.text,
                            page.line_begin,
                            page.line_end,
                            page.total_lines,
                            page.truncated,
                            MAX_RESULT_BYTES,
                        ),
                        MAX_RESULT_BYTES,
                    ))
                }
                "terminal_signal" => {
                    let sig_name = args.get("signal").and_then(Value::as_str).unwrap_or("");
                    let sig_num = signal_number(sig_name)
                        .ok_or_else(|| format!("unsupported terminal signal: {sig_name}"))?;
                    if session.is_closing() {
                        return Err("PTY session is closing".to_string());
                    }
                    session.poll_exit();
                    if !matches!(
                        session.status(),
                        super::terminal_types::SessionStatus::Running
                    ) {
                        return Err(format!(
                            "cannot resolve foreground process group for terminal {}",
                            session.pid
                        ));
                    }
                    let fg = foreground_pgid(session.master_fd()).ok_or_else(|| {
                        format!(
                            "cannot resolve foreground process group for terminal {}",
                            session.pid
                        )
                    })?;
                    let shell_pg = i32::try_from(session.pid).unwrap_or(-1);
                    if sig_name == "SIGKILL" && fg == shell_pg {
                        return Err(
                            "refusing to SIGKILL the terminal shell; terminate the terminal session instead"
                                .to_string(),
                        );
                    }
                    signal_group_raw(fg, sig_num)?;
                    Ok(bound_terminal_text(
                        &format!("delivered {sig_name} to foreground process group {fg}"),
                        MAX_RESULT_BYTES,
                    ))
                }
                "terminal_send" => {
                    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
                    let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(true);
                    let bg = args
                        .get("run_in_background")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    session.begin_send()?;
                    if bg {
                        let label_text = if text.is_empty() { "(input)" } else { text };
                        let label = format!("{sid}: {label_text}");
                        let job_id = next_bg_job_id();
                        let mut rec =
                            JobRecord::new(&job_id, &label, owner_key.map(str::to_string));
                        rec.kind = "pty-send".to_string();
                        jobs.insert_job(rec);
                        let sess = Arc::clone(&session);
                        let jobs_bg = Arc::clone(jobs);
                        let jid = job_id.clone();
                        let payload = text.to_string();
                        // bgv-allow(raw-thread-spawn): owned background terminal send worker settling its registered pty-send job via JobRegistry Condvar.
                        std::thread::spawn(move || {
                            let sink = super::terminal_buf::BgSendJob {
                                jobs: Arc::clone(&jobs_bg),
                                job_id: jid.clone(),
                            };
                            match sess.run_claimed_send(&payload, submit, false, Some(sink), None) {
                                Ok(out) => {
                                    super::terminal_session::settle_bg_job(&jobs_bg, &jid, &out);
                                }
                                Err(e) => {
                                    jobs_bg.settle_external(&jid, JobStatus::Failed, Some(e));
                                }
                            }
                        });
                        return Ok(format!("started background job {job_id}"));
                    }
                    let outcome = session.run_claimed_send(text, submit, false, None, cancel)?;
                    let rendered = render_send(
                        &outcome.viewport,
                        &outcome.wait_reason,
                        &outcome.status,
                        outcome.truncated,
                        MAX_RESULT_BYTES,
                    );
                    Ok(bound_terminal_text(&rendered, MAX_RESULT_BYTES))
                }
                other => Err(format!("unknown terminal tool: {other}")),
            }
        }
    }
}

fn next_bg_job_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ptyjob-{}", n.saturating_add(1))
}

pub fn execute_terminal_with_shared_jobs(
    name: &str,
    args: &Value,
    working_dir: Option<&str>,
    roots: &[PathBuf],
    owner: Option<&str>,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<String, String> {
    execute_terminal_tool(
        name,
        args,
        working_dir,
        roots,
        TerminalCallScope {
            owner: owner.map(str::to_string),
            cancel,
        },
        &default_terminal_registry(),
        &super::jobs::shared_jobs(),
    )
}

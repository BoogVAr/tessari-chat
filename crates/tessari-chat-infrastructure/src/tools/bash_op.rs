//! dsh `bash` foreground executor (`bash -c`) with timeout, process-group kill and markers.

use std::io::Read;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const DEFAULT_TIMEOUT_MS: u64 = 120_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
const TAIL_CAP_BYTES: usize = 262_144;

fn push_capped_tail(buf: &mut Vec<u8>, chunk: &[u8], cap: usize) {
    buf.extend_from_slice(chunk);
    if buf.len() > cap {
        let excess = buf.len() - cap;
        buf.drain(..excess);
    }
}

// Dedicated blocking pipe reader threads with bounded channels (I/O-bound pipe
// blocking: rayon M11/M12 forbids blocking I/O inside rayon closures, not a data-parallel CPU map).
fn spawn_pipe_reader<R>(reader: R, tx: mpsc::SyncSender<Vec<u8>>) -> std::thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    // bgv-allow(raw-thread-spawn): dedicated blocking pipe reader thread (child stdout/stderr pipe I/O, bounded channel backpressure; not CPU data-parallel work).
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(chunk[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    })
}

pub(crate) fn kill_process_group(child: &mut std::process::Child) {
    let pid_str = format!("-{}", child.id());
    let kill_bin = if Path::new("/bin/kill").exists() {
        "/bin/kill"
    } else {
        "kill"
    };
    let _ = Command::new(kill_bin)
        .args(["-KILL", &pid_str])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
}

#[cfg(unix)]
fn timeout_status() -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    ExitStatus::from_raw(9)
}

#[cfg(windows)]
fn timeout_status() -> ExitStatus {
    use std::os::windows::process::ExitStatusExt;
    ExitStatus::from_raw(1)
}

fn child_path_env() -> Option<String> {
    let current = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<&str> = Vec::new();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin"] {
        if Path::new(extra).is_dir() && !current.split(':').any(|p| p == extra) {
            parts.push(extra);
        }
    }
    if parts.is_empty() {
        return None;
    }
    let prefix = parts.join(":");
    Some(if current.is_empty() {
        prefix
    } else {
        format!("{current}:{prefix}")
    })
}

fn drain_available(rx: &mpsc::Receiver<Vec<u8>>, buf: &mut Vec<u8>) {
    while let Ok(chunk) = rx.try_recv() {
        push_capped_tail(buf, &chunk, TAIL_CAP_BYTES);
    }
}

/// Executes `/bin/bash -c <command>` inside `workdir` (already sandbox-resolved).
pub fn run(command: &str, workdir: &Path, timeout_ms: Option<u64>) -> Result<String, String> {
    if command.trim().is_empty() {
        return Err("command must be a non-empty string".to_string());
    }
    if !workdir.is_dir() {
        return Err(format!("workdir is not a directory: {}", workdir.display()));
    }
    let timeout_ms = timeout_ms
        .unwrap_or(DEFAULT_TIMEOUT_MS)
        .clamp(1, MAX_TIMEOUT_MS);
    let timeout = Duration::from_millis(timeout_ms);
    let bash_bin = if Path::new("/bin/bash").exists() {
        "/bin/bash"
    } else {
        "bash"
    };
    let mut cmd = Command::new(bash_bin);
    cmd.arg("-c")
        .arg(command)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path_env) = child_path_env() {
        cmd.env("PATH", path_env);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to start bash: {e}"))?;
    let (out_tx, out_rx) = mpsc::sync_channel::<Vec<u8>>(64);
    let (err_tx, err_rx) = mpsc::sync_channel::<Vec<u8>>(64);
    let out_handle = child.stdout.take().map(|s| spawn_pipe_reader(s, out_tx));
    let err_handle = child.stderr.take().map(|s| spawn_pipe_reader(s, err_tx));

    let started = Instant::now();
    let mut timed_out = false;
    let mut out_buf: Vec<u8> = Vec::new();
    let mut err_buf: Vec<u8> = Vec::new();
    let status = loop {
        drain_available(&out_rx, &mut out_buf);
        drain_available(&err_rx, &mut err_buf);
        match child.try_wait() {
            Ok(Some(st)) => {
                // Bounded grace for pipe reader threads to flush already-sent tail bytes.
                std::thread::sleep(Duration::from_millis(30));
                drain_available(&out_rx, &mut out_buf);
                drain_available(&err_rx, &mut err_buf);
                break st;
            }
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    kill_process_group(&mut child);
                    let _ = child.wait();
                    std::thread::sleep(Duration::from_millis(20));
                    drain_available(&out_rx, &mut out_buf);
                    drain_available(&err_rx, &mut err_buf);
                    break timeout_status();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                kill_process_group(&mut child);
                let _ = child.wait();
                return Err(format!("failed waiting for bash: {e}"));
            }
        }
    };
    drop(out_rx);
    drop(err_rx);
    if timed_out {
        // Group SIGKILL closed all pipes; joining is now bounded and ensures no reader outlives call.
        if let Some(h) = out_handle {
            let _ = h.join();
        }
        if let Some(h) = err_handle {
            let _ = h.join();
        }
    } else {
        // Never block joining reader pipes when an untracked grandchild still holds stdout open.
        drop(out_handle);
        drop(err_handle);
    }

    let out = String::from_utf8_lossy(&out_buf).into_owned();
    let err = String::from_utf8_lossy(&err_buf).into_owned();
    Ok(render_result(&out, &err, &status, timed_out, timeout_ms))
}

fn render_result(
    out: &str,
    err: &str,
    status: &ExitStatus,
    timed_out: bool,
    timeout_ms: u64,
) -> String {
    let mut body = out.to_string();
    if !err.is_empty() {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str("[stderr]\n");
        body.push_str(err);
    }
    if body.is_empty() {
        body = "(no output)".to_string();
    }
    let mut markers: Vec<String> = Vec::new();
    if timed_out {
        markers.push(format!("[timed out after {timeout_ms}ms]"));
    }
    #[cfg(unix)]
    let signal: Option<i32> = {
        use std::os::unix::process::ExitStatusExt;
        status.signal()
    };
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    if let Some(sig) = signal {
        markers.push(format!("[killed by signal: {sig}]"));
    } else if status.code() != Some(0) {
        let code = status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "signal".to_string());
        markers.push(format!("[exit code: {code}]"));
    }
    if markers.is_empty() {
        return body;
    }
    if !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(&markers.join("\n"));
    body
}

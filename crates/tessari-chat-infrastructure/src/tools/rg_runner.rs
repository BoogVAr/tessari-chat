//! Bounded `rg` subprocess runner (`--no-config`, process-group timeout kill).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const RAW_STDOUT_CAP: usize = 20_000_000;
const STDERR_CAP: usize = 1_000_000;

pub(crate) struct RgRun {
    pub code: i32,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    pub overflow: bool,
}

pub(crate) fn stderr_tail(stderr: &str, max_chars: usize) -> String {
    let trimmed = stderr.trim();
    let total = trimmed.chars().count();
    let skip = total.saturating_sub(max_chars);
    trimmed.chars().skip(skip).collect()
}

pub(crate) fn rg_binary() -> Result<PathBuf, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(':').filter(|d| !d.is_empty()) {
            candidates.push(Path::new(dir).join("rg"));
        }
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/rg"));
    candidates.push(PathBuf::from("/usr/local/bin/rg"));
    candidates.push(PathBuf::from(
        "/Applications/Strata.app/Contents/Resources/harness/node_modules/@vscode/ripgrep-darwin-arm64/bin/rg",
    ));
    for c in candidates {
        if c.is_file() {
            return Ok(c);
        }
    }
    Err("ripgrep (rg) executable not found in PATH or standard locations".to_string())
}

// bgv-allow(raw-thread-spawn): dedicated blocking pipe reader thread (child stdout/stderr pipe I/O, not request or CPU data-parallel work; bounded channel backpressure).
fn spawn_reader<R>(reader: R, tx: mpsc::SyncSender<Vec<u8>>) -> std::thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    // bgv-allow(raw-thread-spawn): dedicated blocking pipe reader thread (child stdout/stderr pipe I/O, bounded channel backpressure; not CPU data-parallel work).
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut buf = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    })
}

pub(crate) fn run_rg(
    rg: &Path,
    args: &[String],
    cwd: &Path,
    timeout: Duration,
) -> Result<RgRun, String> {
    let mut cmd = Command::new(rg);
    cmd.arg("--no-config")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| format!("failed to run rg: {e}"))?;
    let (out_tx, out_rx) = mpsc::sync_channel::<Vec<u8>>(128);
    let (err_tx, err_rx) = mpsc::sync_channel::<Vec<u8>>(32);
    let oh = child.stdout.take().map(|s| spawn_reader(s, out_tx));
    let eh = child.stderr.take().map(|s| spawn_reader(s, err_tx));

    let started = Instant::now();
    let mut timed_out = false;
    let mut raw_out: Vec<u8> = Vec::new();
    let mut raw_err: Vec<u8> = Vec::new();
    let mut overflow = false;
    let status = loop {
        while let Ok(chunk) = out_rx.try_recv() {
            if raw_out.len().saturating_add(chunk.len()) <= RAW_STDOUT_CAP {
                raw_out.extend_from_slice(&chunk);
            } else {
                overflow = true;
            }
        }
        while let Ok(chunk) = err_rx.try_recv() {
            if raw_err.len().saturating_add(chunk.len()) <= STDERR_CAP {
                raw_err.extend_from_slice(&chunk);
            }
        }
        if overflow {
            super::bash_op::kill_process_group(&mut child);
            break child.wait().map_err(|e| e.to_string())?;
        }
        match child.try_wait() {
            Ok(Some(st)) => {
                std::thread::sleep(Duration::from_millis(20));
                while let Ok(chunk) = out_rx.try_recv() {
                    if raw_out.len().saturating_add(chunk.len()) <= RAW_STDOUT_CAP {
                        raw_out.extend_from_slice(&chunk);
                    } else {
                        overflow = true;
                    }
                }
                while let Ok(chunk) = err_rx.try_recv() {
                    if raw_err.len().saturating_add(chunk.len()) <= STDERR_CAP {
                        raw_err.extend_from_slice(&chunk);
                    }
                }
                break st;
            }
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    super::bash_op::kill_process_group(&mut child);
                    break child.wait().map_err(|e| e.to_string())?;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                super::bash_op::kill_process_group(&mut child);
                let _ = child.wait();
                return Err(format!("failed waiting for rg: {e}"));
            }
        }
    };
    drop(out_rx);
    drop(err_rx);
    if timed_out || overflow {
        if let Some(h) = oh {
            let _ = h.join();
        }
        if let Some(h) = eh {
            let _ = h.join();
        }
    } else {
        drop(oh);
        drop(eh);
    }
    Ok(RgRun {
        code: status.code().unwrap_or(-1),
        timed_out,
        stdout: String::from_utf8_lossy(&raw_out).into_owned(),
        stderr: String::from_utf8_lossy(&raw_err).into_owned(),
        overflow,
    })
}

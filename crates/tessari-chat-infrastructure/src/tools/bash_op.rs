//! Shared child-process primitives for dsh `bash` (process groups, pipe readers, signals).

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;

pub(crate) struct SpawnedShell {
    pub child: Child,
    pub rx: mpsc::Receiver<(bool, Vec<u8>)>,
}

pub(crate) fn kill_process_group(child: &mut Child) {
    signal_group(child.id(), "KILL");
    let _ = child.kill();
}

pub(crate) fn signal_group(pgid: u32, sig: &str) {
    let kill_bin = if Path::new("/bin/kill").exists() {
        "/bin/kill"
    } else {
        "kill"
    };
    let flag = format!("-{sig}");
    let target = format!("-{}", pgid);
    let _ = Command::new(kill_bin)
        .args([flag.as_str(), target.as_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub(crate) fn child_path_env() -> Option<String> {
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

// Dedicated blocking pipe reader threads with a bounded channel: rayon M11/M12 forbids
// blocking pipe I/O inside rayon closures; sync_channel gives backpressure to child writers.
fn spawn_pipe_reader<R>(reader: R, is_stderr: bool, tx: mpsc::SyncSender<(bool, Vec<u8>)>)
where
    R: Read + Send + 'static,
{
    // bgv-allow(raw-thread-spawn): dedicated blocking pipe reader forwarding child stdout/stderr chunks over a bounded channel (I/O-bound pipe wait, not CPU data-parallel work).
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send((is_stderr, chunk[..n].to_vec())).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

/// Spawns `/bin/bash -c <command>` in its own process group inside `workdir` (already sandbox-resolved).
pub(crate) fn spawn_shell(command: &str, workdir: &Path) -> Result<SpawnedShell, String> {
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
    let (tx, rx) = mpsc::sync_channel::<(bool, Vec<u8>)>(256);
    if let Some(out) = child.stdout.take() {
        spawn_pipe_reader(out, false, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        spawn_pipe_reader(err, true, tx);
    }
    Ok(SpawnedShell { child, rx })
}

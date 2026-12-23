//! Loopback sidecar port management.
//!
//! Root cause of the "engine not found / launch stuck" class of failures
//! (found live 2026-12-23): every managed sidecar binds the same fixed
//! loopback port (default 47931). A leftover process from an earlier launch
//! — an `mlx_lm.server` that outlived its engine, a crashed `llama-server` —
//! keeps the port, so the next spawn fails to bind, the readiness poll never
//! sees the new server, and every subsequent launch fails the same way until
//! the machine reboots. Before spawning, the port is reclaimed: a listener
//! that belongs to one of our known sidecars is killed; a foreign listener
//! gets a clear error naming the conflict instead of a silent hang.

use std::time::Duration;

/// Sidecar command-line markers: a listener whose command line contains one
/// of these is a leftover this app family started and may be reclaimed.
/// Anything else on the port is foreign and never touched.
const SIDECAR_MARKERS: &[&str] = &[
    "llama-server",
    "mlx_lm.server",
    "strata-poly",
    "strata launch",
];

/// True when something already listens on the loopback port.
async fn port_listening(port: u16) -> bool {
    tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_ok()
}

/// PIDs listening on the port (via `lsof`; empty when none or lsof fails).
fn listener_pids(port: u16) -> Vec<u32> {
    // Single-arg `-tiTCP:<port>` — splitting the -i value into its own
    // argument makes lsof treat it as a file name and return nothing
    // (verified 2026-12-23 against lsof 4.91).
    let output = std::process::Command::new("lsof")
        .args([&format!("-tiTCP:{port}"), "-sTCP:LISTEN"])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|pid| pid.parse::<u32>().ok())
        .collect()
}

/// The command line of a PID (`ps -p <pid> -o command=`).
fn pid_command(pid: u32) -> Option<String> {
    let output = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .ok()?;
    let line = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!line.is_empty()).then_some(line)
}

/// Kills a leftover sidecar listening on `port` so a fresh server can bind.
///
/// Returns `Ok(())` when the port is free (nothing was listening, or a
/// known sidecar was killed and the port came free). Returns `Err` naming
/// the foreign process when the listener is not ours to kill.
pub async fn reclaim_loopback_port(port: u16) -> Result<(), String> {
    if !port_listening(port).await {
        return Ok(());
    }
    for pid in listener_pids(port) {
        let Some(command) = pid_command(pid) else {
            continue;
        };
        if SIDECAR_MARKERS
            .iter()
            .any(|marker| command.contains(marker))
        {
            let _ = std::process::Command::new("kill")
                .arg(pid.to_string())
                .status();
        } else {
            return Err(format!(
                "port {port} is held by a foreign process (pid {pid}: {command}) — stop it or set TESSARI_CHAT_PORT"
            ));
        }
    }
    for _ in 0..20 {
        if !port_listening(port).await {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!(
        "port {port} did not come free after reclaiming the leftover sidecar"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_listener_means_nothing_to_reclaim() {
        // Port 1 is never listened on; the connect probe must fail fast.
        assert!(!port_listening_blocking(1));
    }

    fn port_listening_blocking(port: u16) -> bool {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    }

    #[test]
    fn sidecar_markers_match_known_servers() {
        assert!(SIDECAR_MARKERS
            .iter()
            .any(|m| "python3 -m mlx_lm.server --port 1".contains(*m)));
        assert!(SIDECAR_MARKERS
            .iter()
            .any(|m| "/bin/llama-server --model x".contains(*m)));
        assert!(!SIDECAR_MARKERS
            .iter()
            .any(|m| "java -jar something".contains(*m)));
    }
}

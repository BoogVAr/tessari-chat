//! Non-interactive argument-array SSH transport (`SH2`).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tessari_chat_types::{
    validate_port_u32, validate_remote_target_dir, validate_ssh_host_draft, SshHost, SshHostDraft,
    DEFAULT_SSH_CONNECT_TIMEOUT_SECS,
};
use thiserror::Error;
use tokio::process::Command;

/// Default overall execution timeout budget in seconds for one remote SSH command.
pub const DEFAULT_SSH_EXEC_TIMEOUT_SECS: u64 = 30;
/// Maximum number of entries returned by one remote directory listing.
pub const MAX_REMOTE_DIR_ENTRIES: usize = 500;

/// Explicit non-secret error categories produced by the SSH transport.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SshTransportError {
    /// Host or remote directory failed validation before any process was spawned.
    #[error("invalid SSH target: {reason}")]
    InvalidTarget {
        /// Non-secret reason text.
        reason: String,
    },
    /// Destination host or network could not be reached.
    #[error("SSH host unreachable: {detail}")]
    Unreachable {
        /// Bounded control-normalized stderr excerpt.
        detail: String,
    },
    /// Authentication or host-key verification failed.
    #[error("SSH authentication failed: {detail}")]
    AuthFailed {
        /// Bounded control-normalized stderr excerpt.
        detail: String,
    },
    /// Overall execution timeout elapsed and the child process was killed.
    #[error("SSH command timed out after {seconds} s")]
    Timeout {
        /// Budget in seconds (rounded up, minimum 1).
        seconds: u64,
    },
    /// Remote command exited with a non-zero status code.
    #[error("remote command exited with code {code}: {detail}")]
    RemoteExit {
        /// Remote exit code (255 when terminated by signal).
        code: i32,
        /// Bounded control-normalized stderr excerpt.
        detail: String,
    },
    /// Local process spawn or pipe I/O failed before remote exit status was obtained.
    #[error("SSH command failed to execute: {detail}")]
    CommandFailed {
        /// Bounded non-secret detail text.
        detail: String,
    },
}

/// POSIX single-quote escaping of one remote shell argument (`'` becomes `'"'"'`).
pub fn shell_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\"'\"'"))
}

/// Builds the exact `ssh` argument vector (options, `--`, destination, quoted remote command).
pub fn build_ssh_argv(
    target: &SshHost,
    remote_dir: &str,
    remote_command: &str,
) -> Result<Vec<OsString>, SshTransportError> {
    let draft = SshHostDraft {
        name: target.name.clone(),
        hostname: target.hostname.clone(),
        port: target.port,
        username: target.username.clone(),
        identity_file: target.identity_file.clone(),
        added_from_config: target.added_from_config,
    };
    validate_ssh_host_draft(&draft)
        .and_then(|()| validate_port_u32(u32::from(target.port)).map(|_| ()))
        .map_err(|e| SshTransportError::InvalidTarget {
            reason: e.to_string(),
        })?;
    validate_remote_target_dir(remote_dir).map_err(|e| SshTransportError::InvalidTarget {
        reason: e.to_string(),
    })?;

    let mut argv: Vec<OsString> = vec![
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        format!("ConnectTimeout={DEFAULT_SSH_CONNECT_TIMEOUT_SECS}").into(),
        "-p".into(),
        target.port.to_string().into(),
    ];
    if let Some(ident) = &target.identity_file {
        argv.push("-i".into());
        argv.push(ident.clone().into());
    }
    argv.push("--".into());
    argv.push(target.ssh_destination().into());
    argv.push(
        format!(
            "cd {} && exec bash -c {}",
            shell_quote(remote_dir),
            shell_quote(remote_command)
        )
        .into(),
    );
    Ok(argv)
}

/// Injectable async transport for running non-interactive commands on an SSH host.
#[async_trait::async_trait]
pub trait SshTransport: Send + Sync {
    /// Runs `remote_command` inside `remote_dir` on `target` and returns stdout on success.
    async fn run_ssh_command(
        &self,
        target: &SshHost,
        remote_dir: &str,
        remote_command: &str,
    ) -> Result<String, SshTransportError>;

    /// Lists non-empty entries of `remote_dir` (capped at `MAX_REMOTE_DIR_ENTRIES`).
    async fn list_remote_dir(
        &self,
        target: &SshHost,
        remote_dir: &str,
    ) -> Result<Vec<String>, SshTransportError> {
        validate_remote_target_dir(remote_dir).map_err(|e| SshTransportError::InvalidTarget {
            reason: e.to_string(),
        })?;
        let out = self.run_ssh_command(target, remote_dir, "ls -1").await?;
        Ok(out
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(MAX_REMOTE_DIR_ENTRIES)
            .map(str::to_string)
            .collect())
    }
}

/// System OpenSSH adapter using argument arrays only (no outer local shell).
pub struct SystemSshTransport {
    ssh_bin: PathBuf,
    exec_timeout: Duration,
}

impl Default for SystemSshTransport {
    fn default() -> Self {
        Self::new(PathBuf::from("/usr/bin/ssh"))
    }
}

impl SystemSshTransport {
    /// Creates a transport invoking the executable at `ssh_bin`.
    pub fn new(ssh_bin: impl Into<PathBuf>) -> Self {
        Self {
            ssh_bin: ssh_bin.into(),
            exec_timeout: Duration::from_secs(DEFAULT_SSH_EXEC_TIMEOUT_SECS),
        }
    }

    /// Overrides the overall execution timeout budget (used for bounded probes/tests).
    pub fn with_exec_timeout(mut self, timeout: Duration) -> Self {
        self.exec_timeout = timeout;
        self
    }
}

#[async_trait::async_trait]
impl SshTransport for SystemSshTransport {
    async fn run_ssh_command(
        &self,
        target: &SshHost,
        remote_dir: &str,
        remote_command: &str,
    ) -> Result<String, SshTransportError> {
        let argv = build_ssh_argv(target, remote_dir, remote_command)?;
        let mut cmd = Command::new(&self.ssh_bin);
        cmd.args(&argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let out = match tokio::time::timeout(self.exec_timeout, cmd.output()).await {
            Ok(res) => res.map_err(|e| SshTransportError::CommandFailed {
                detail: clean_detail(&e.to_string()),
            })?,
            Err(_) => {
                let ms = self.exec_timeout.as_millis().saturating_add(999) / 1000;
                let seconds = u64::try_from(ms).unwrap_or(u64::MAX).max(1);
                return Err(SshTransportError::Timeout { seconds });
            }
        };
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        let code = out.status.code().unwrap_or(255);
        let mut detail = clean_detail(&String::from_utf8_lossy(&out.stderr));
        if detail.is_empty() {
            detail = format!("ssh exited with status {code}");
        }
        let lower = detail.to_lowercase();
        if [
            "permission denied",
            "authentication failed",
            "host key verification failed",
            "too many authentication failures",
            "no matching host key type",
            "no matching key exchange method",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        {
            return Err(SshTransportError::AuthFailed { detail });
        }
        if [
            "connection refused",
            "no route to host",
            "network is unreachable",
            "could not resolve hostname",
            "connection timed out",
            "operation timed out",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        {
            return Err(SshTransportError::Unreachable { detail });
        }
        Err(SshTransportError::RemoteExit { code, detail })
    }
}

fn clean_detail(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    mapped
        .trim()
        .chars()
        .take(300)
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[cfg(test)]
#[path = "ssh_transport_tests.rs"]
mod ssh_transport_tests;

//! Shared SSH host, config candidate and remote target value types (`GOAL-013`).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default SSH port (`22`) per OpenSSH convention.
pub const DEFAULT_SSH_PORT: u16 = 22;
/// Default bounded TCP connect timeout in seconds for non-interactive SSH.
pub const DEFAULT_SSH_CONNECT_TIMEOUT_SECS: u64 = 10;
/// Maximum alias or host display name length.
pub const MAX_SSH_LABEL_LEN: usize = 128;

/// Non-secret validation error for SSH host and remote target inputs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SshValidationError {
    /// A required field was empty after trimming.
    #[error("field '{field}' must not be empty")]
    EmptyField {
        /// Field name.
        field: &'static str,
    },
    /// A field failed its safe-character or format rule.
    #[error("field '{field}' rejected: {reason}")]
    InvalidField {
        /// Field name.
        field: &'static str,
        /// Non-secret reason code text.
        reason: &'static str,
    },
    /// Port outside `1..=65535`.
    #[error("ssh port must be between 1 and 65535")]
    InvalidPort,
}

/// Persisted SSH host connection profile (never holds passwords or private key bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshHost {
    /// Stable row identifier (UUID v4 string).
    pub id: String,
    /// Display name / alias (unique case-insensitively in the registry).
    pub name: String,
    /// Destination host name or IPv4/IPv6 address.
    pub hostname: String,
    /// SSH port (`1..=65535`, default `22`).
    pub port: u16,
    /// Optional remote username (`""` means ssh's default user).
    pub username: String,
    /// Optional `IdentityFile` path reference string (bytes never read by us).
    pub identity_file: Option<String>,
    /// Whether imported from `~/.ssh/config` or added manually (`false`).
    pub added_from_config: bool,
}

impl SshHost {
    /// Builds the safe `user@host` or `host` destination token from validated fields.
    pub fn ssh_destination(&self) -> String {
        if self.username.is_empty() {
            self.hostname.clone()
        } else {
            format!("{}@{}", self.username, self.hostname)
        }
    }
}

/// Validated input for creating a manual or imported `SshHost`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshHostDraft {
    /// Display name / alias.
    pub name: String,
    /// Destination hostname or IP address.
    pub hostname: String,
    /// SSH port (`1..=65535`).
    pub port: u16,
    /// Remote username (`""` allowed).
    pub username: String,
    /// Optional identity file path string.
    pub identity_file: Option<String>,
    /// Whether this profile came from `~/.ssh/config`.
    pub added_from_config: bool,
}

/// One concrete importable alias parsed from `~/.ssh/config` (wildcards excluded).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConfigCandidate {
    /// Concrete `Host` alias (never contains `*` or `?` and never starts with `-`).
    pub alias: String,
    /// Resolved `HostName` (defaults to alias).
    pub hostname: String,
    /// Resolved `Port` (defaults to `22`).
    pub port: u16,
    /// Resolved `User` (`""` when omitted).
    pub username: String,
    /// Optional `IdentityFile` path string.
    pub identity_file: Option<String>,
}

impl SshConfigCandidate {
    /// Converts this import candidate into a registry draft (`added_from_config = true`).
    pub fn to_draft(&self) -> SshHostDraft {
        SshHostDraft {
            name: self.alias.clone(),
            hostname: self.hostname.clone(),
            port: self.port,
            username: self.username.clone(),
            identity_file: self.identity_file.clone(),
            added_from_config: true,
        }
    }
}

/// Validated per-chat remote working location (`Remote` when present on a chat).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteTarget {
    /// Persisted `SshHost` row id in the local registry.
    pub host_id: String,
    /// Absolute remote directory path (`/...` required, never `~` or `..`).
    pub remote_dir: String,
}

impl RemoteTarget {
    /// Validates and constructs a remote target with absolute directory rule.
    pub fn new(
        host_id: impl Into<String>,
        remote_dir: impl Into<String>,
    ) -> Result<Self, SshValidationError> {
        let host_id = host_id.into();
        let remote_dir = remote_dir.into();
        validate_host_id(&host_id)?;
        validate_remote_target_dir(&remote_dir)?;
        Ok(Self {
            host_id,
            remote_dir,
        })
    }
}

/// Validates an integer SSH port is within `1..=65535`.
pub fn validate_port_u32(port: u32) -> Result<u16, SshValidationError> {
    if (1..=65535).contains(&port) {
        u16::try_from(port).map_err(|_| SshValidationError::InvalidPort)
    } else {
        Err(SshValidationError::InvalidPort)
    }
}

/// Validates a host draft against injection, metacharacter and length rules.
pub fn validate_ssh_host_draft(draft: &SshHostDraft) -> Result<(), SshValidationError> {
    if draft.name.trim().is_empty() {
        return Err(SshValidationError::EmptyField { field: "name" });
    }
    if draft.name.chars().count() > MAX_SSH_LABEL_LEN
        || draft.name.starts_with('-')
        || !draft
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(SshValidationError::InvalidField {
            field: "name",
            reason: "use 1..=128 ASCII letters, digits, dot, underscore or hyphen without leading hyphen",
        });
    }
    if draft.hostname.is_empty() {
        return Err(SshValidationError::EmptyField { field: "hostname" });
    }
    if draft.hostname.starts_with('-')
        || !draft
            .hostname
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
    {
        return Err(SshValidationError::InvalidField {
            field: "hostname",
            reason: "use a hostname or IP literal without whitespace, shell metacharacters or leading hyphen",
        });
    }
    if !draft.username.is_empty()
        && (draft.username.starts_with('-')
            || !draft
                .username
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
    {
        return Err(SshValidationError::InvalidField {
            field: "username",
            reason: "use letters, digits, dot, underscore or hyphen without leading hyphen",
        });
    }
    if let Some(path) = &draft.identity_file {
        if path.trim().is_empty() || path.starts_with('-') || path.chars().any(|c| c.is_control()) {
            return Err(SshValidationError::InvalidField {
                field: "identity_file",
                reason: "path must be non-blank without leading hyphen or control characters",
            });
        }
    }
    Ok(())
}

/// Validates a registry host id is non-empty and safe.
pub fn validate_host_id(host_id: &str) -> Result<(), SshValidationError> {
    if host_id.trim().is_empty() {
        return Err(SshValidationError::EmptyField { field: "host_id" });
    }
    if host_id != host_id.trim() || host_id.chars().any(|c| c.is_control()) {
        return Err(SshValidationError::InvalidField {
            field: "host_id",
            reason: "id must not have surrounding whitespace or control characters",
        });
    }
    Ok(())
}

/// Validates a remote directory is absolute `/...` without `..` or control chars.
pub fn validate_remote_target_dir(remote_dir: &str) -> Result<(), SshValidationError> {
    if remote_dir.starts_with('/')
        && !remote_dir.chars().any(|c| c.is_control())
        && !remote_dir.split('/').any(|seg| seg == "..")
    {
        Ok(())
    } else {
        Err(SshValidationError::InvalidField {
            field: "remote_dir",
            reason: "must be absolute starting with / without control chars or .. segments",
        })
    }
}

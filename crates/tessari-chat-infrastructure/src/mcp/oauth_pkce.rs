//! Pure OAuth 2.1 PKCE `S256`, `state` and canonical resource URI helpers.

use sha2::{Digest, Sha256};

use super::encoding::base64url_nopad;
use super::error::{McpError, McpResult};

/// PKCE verifier + challenge pair (Debug redacts verifier).
pub struct PkcePair {
    /// Code verifier (43..128 unreserved chars).
    pub verifier: String,
    /// `S256` code challenge.
    pub challenge: String,
}

impl std::fmt::Debug for PkcePair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PkcePair")
            .field("verifier", &"****")
            .field("challenge", &self.challenge)
            .finish()
    }
}

/// Generates a 32-byte verifier (43 base64url chars) and its `S256` challenge.
pub fn generate_pkce() -> PkcePair {
    let mut raw = [0_u8; 32];
    let u1 = uuid::Uuid::new_v4();
    let u2 = uuid::Uuid::new_v4();
    raw[..16].copy_from_slice(u1.as_bytes());
    raw[16..].copy_from_slice(u2.as_bytes());
    let verifier = base64url_nopad(&raw);
    let challenge = pkce_challenge_s256(&verifier);
    PkcePair {
        verifier,
        challenge,
    }
}

/// Computes `BASE64URL_NOPAD(SHA256(verifier ASCII))`.
pub fn pkce_challenge_s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64url_nopad(&digest)
}

/// Generates a 64-character lowercase hex random `state` value from two UUIDv4s.
pub fn generate_state() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Constant-work comparison for equal-length secrets (no early content exit).
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let diff = ab
        .iter()
        .zip(bb.iter())
        .fold(0_u8, |acc, (x, y)| acc | (x ^ y));
    diff == 0
}

/// RFC 8707 canonical resource URI per MCP authorization spec L224-250:
/// lowercase scheme/host, default port removed, fragment REFUSED (spec lists `#fragment`
/// as invalid), no trailing slash on bare root (`https://mcp.example.com`), non-default port kept.
pub fn canonical_resource_uri(raw: &str) -> McpResult<String> {
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| McpError::InvalidParameter {
        reason: "resource URI must be an absolute http(s) URI with scheme".to_string(),
    })?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(McpError::InvalidParameter {
            reason: "resource URI scheme must be http or https".to_string(),
        });
    }
    if url.fragment().is_some() {
        return Err(McpError::InvalidParameter {
            reason: "resource URI must not contain a fragment".to_string(),
        });
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(McpError::InvalidParameter {
            reason: "resource URI must not contain userinfo".to_string(),
        });
    }
    let host = url.host_str().ok_or_else(|| McpError::InvalidParameter {
        reason: "resource URI must include a host".to_string(),
    })?;
    let host_fmt = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let mut out = format!("{}://{}", url.scheme(), host_fmt);
    if let Some(port) = url.port() {
        out.push_str(&format!(":{port}"));
    }
    let path = url.path();
    if !path.is_empty() && path != "/" {
        out.push_str(path);
    }
    if let Some(query) = url.query() {
        if !query.is_empty() {
            out.push('?');
            out.push_str(query);
        }
    }
    Ok(out)
}

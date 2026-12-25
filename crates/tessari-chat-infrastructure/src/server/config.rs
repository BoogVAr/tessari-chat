//! Server settings (serde defaults) and Host/CORS allowlists.

use std::net::IpAddr;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::error::{ServerError, ServerResult};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettings {
    pub host: String,
    pub port: u16,
    pub api_prefix: String,
    pub api_key: String,
    pub share_lan: bool,
    pub auto_start: bool,
    pub cors_origin: String,
    pub trusted_hosts: Vec<String>,
    pub max_in_flight: usize,
    pub rate_limit_per_min: u64,
    pub max_body_bytes: usize,
    pub request_timeout_secs: u64,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 48731,
            api_prefix: "/v1".to_string(),
            api_key: String::new(),
            share_lan: false,
            auto_start: false,
            cors_origin: String::new(),
            trusted_hosts: Vec::new(),
            max_in_flight: 4,
            rate_limit_per_min: 120,
            max_body_bytes: 8 * 1024 * 1024,
            request_timeout_secs: 600,
        }
    }
}

impl std::fmt::Debug for ServerSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("api_key", &"[redacted]")
            .finish()
    }
}

fn valid_prefix(prefix: &str) -> bool {
    prefix.len() > 1
        && prefix.starts_with('/')
        && !prefix
            .chars()
            .any(|c| c.is_whitespace() || c == '?' || c == '#' || c.is_control())
}

impl ServerSettings {
    pub fn validate(&self) -> ServerResult<()> {
        if !valid_prefix(&self.api_prefix) {
            return Err(ServerError::Validation(
                "api_prefix must start with '/' and contain no spaces, '?' or '#'".to_string(),
            ));
        }
        if self.max_in_flight == 0 {
            return Err(ServerError::Validation(
                "max_in_flight must be at least 1".to_string(),
            ));
        }
        if self.request_timeout_secs == 0 {
            return Err(ServerError::Validation(
                "request_timeout_secs must be positive".to_string(),
            ));
        }
        if self.max_body_bytes < 1024 {
            return Err(ServerError::Validation(
                "max_body_bytes must be at least 1024".to_string(),
            ));
        }
        if self.cors_origin == "*" || self.cors_origin.chars().any(char::is_whitespace) {
            return Err(ServerError::Validation(
                "cors_origin must be an explicit origin, not '*'".to_string(),
            ));
        }
        if !self.is_loopback_bind() && self.api_key.trim().is_empty() {
            return Err(ServerError::Validation(
                "an API key is required when the server is shared beyond loopback".to_string(),
            ));
        }
        Ok(())
    }

    pub fn is_loopback_bind(&self) -> bool {
        if self.share_lan {
            return false;
        }
        matches!(self.host.as_str(), "127.0.0.1" | "localhost" | "::1")
    }

    pub fn effective_bind_host(&self) -> String {
        if self.share_lan {
            "0.0.0.0".to_string()
        } else {
            self.host.clone()
        }
    }

    pub fn normalized_prefix(&self) -> String {
        self.api_prefix.trim_end_matches('/').to_string()
    }

    pub fn bare_url_for_port(&self, port: u16) -> String {
        let bind = self.effective_bind_host();
        let host = if bind == "0.0.0.0" || bind == "::" || bind.is_empty() {
            "127.0.0.1".to_string()
        } else if bind.contains(':') && !bind.starts_with('[') {
            format!("[{bind}]")
        } else {
            bind
        };
        format!("http://{host}:{port}")
    }

    pub fn base_url_for_port(&self, port: u16) -> String {
        format!(
            "{}{}",
            self.bare_url_for_port(port),
            self.normalized_prefix()
        )
    }
}

fn split_host_port(raw: &str) -> Option<(String, Option<u16>)> {
    if raw.is_empty()
        || raw.contains('@')
        || raw.contains('/')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    if let Some(rest) = raw.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = rest[..close].to_string();
        let tail = &rest[close + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            let digits = tail.strip_prefix(':')?;
            Some(digits.parse::<u16>().ok()?)
        };
        return Some((host, port));
    }
    if raw.matches(':').count() > 1 {
        return Some((raw.to_string(), None));
    }
    match raw.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => Some((h.to_string(), Some(p.parse::<u16>().ok()?))),
        _ => Some((raw.to_string(), None)),
    }
}

pub fn is_valid_host_header(
    host_header: &str,
    settings: &ServerSettings,
    actual_port: u16,
) -> bool {
    let Some((host, port)) = split_host_port(host_header) else {
        return false;
    };
    if let Some(p) = port {
        if p != actual_port {
            return false;
        }
    }
    let host_lc = host.to_ascii_lowercase();
    if host_lc == "localhost"
        || host_lc == settings.host.trim_matches(['[', ']']).to_ascii_lowercase()
    {
        return true;
    }
    if IpAddr::from_str(&host).is_ok() {
        return true;
    }
    settings
        .trusted_hosts
        .iter()
        .filter_map(|t| split_host_port(t))
        .any(|(th, tp)| {
            th.eq_ignore_ascii_case(&host) && tp.map(|p| p == actual_port).unwrap_or(true)
        })
}

pub fn is_allowed_cors_origin(origin: &str, settings: &ServerSettings) -> bool {
    if origin.is_empty() || origin == "null" {
        return false;
    }
    if !settings.cors_origin.is_empty() {
        return origin == settings.cors_origin;
    }
    let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = authority.split(':').next().unwrap_or("");
    let host = authority
        .strip_prefix('[')
        .and_then(|r| r.split(']').next())
        .unwrap_or(host);
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

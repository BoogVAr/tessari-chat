//! dsh `web_fetch` tool over public-only SSRF-guarded HTTP transport and HTML->markdown render.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use futures::StreamExt;
use serde_json::Value;
use tessari_chat_core::engines::ToolSpec;

use super::web_bridge::run_web_future;
use super::web_format::{
    classify_content_type, format_fetch_output, is_public_ip, parse_charset_supported, take_chars,
    validate_fetch_url,
};
use super::web_types::{fetch_schema_string, FetchLimits, FetchOutcome, FETCH_USER_AGENT};

pub fn web_fetch_tool_spec() -> ToolSpec {
    ToolSpec {
        name: "web_fetch".to_string(),
        description: "Fetch the content of a specific HTTP(S) URL and return it decoded to text."
            .to_string(),
        parameters_json: fetch_schema_string(),
    }
}

pub fn execute_web_fetch_tool(args: &Value) -> Result<String, String> {
    execute_web_fetch_with_limits(args, &FetchLimits::default())
}

pub fn execute_web_fetch_with_limits(args: &Value, limits: &FetchLimits) -> Result<String, String> {
    super::web_types::validate_web_fetch_schema(args)?;
    let raw = args.get("url").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() {
        return Err("url must be a non-empty string".to_string());
    }
    let outcome = run_web_future(
        fetch_async(raw.to_string(), limits.clone()),
        limits.timeout_ms,
        "web fetch timed out",
    )?;
    Ok(format_fetch_output(&outcome, limits.max_output_chars))
}

fn origin_of(u: &reqwest::Url) -> String {
    let host = u.host_str().unwrap_or("");
    let h_fmt = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    match u.port() {
        Some(p) => format!("{}://{h_fmt}:{p}", u.scheme()),
        None => format!("{}://{h_fmt}", u.scheme()),
    }
}

fn same_origin(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str().map(str::to_ascii_lowercase) == b.host_str().map(str::to_ascii_lowercase)
        && a.port_or_known_default() == b.port_or_known_default()
}

async fn resolve_host_ips(url: &reqwest::Url) -> Result<(String, Vec<IpAddr>), String> {
    let host = url.host_str().unwrap_or("").to_string();
    if let Ok(lit) = host.parse::<IpAddr>() {
        return Ok((host, vec![lit]));
    }
    let port = url.port_or_known_default().unwrap_or(80);
    let looked = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .map_err(|_| format!("hostname \"{host}\" resolved to no addresses"))?
    .map_err(|e| format!("web fetch failed: {e}"))?;
    let mut ips: Vec<IpAddr> = Vec::new();
    for sa in looked {
        if !ips.contains(&sa.ip()) {
            ips.push(sa.ip());
        }
    }
    if ips.is_empty() {
        return Err(format!("hostname \"{host}\" resolved to no addresses"));
    }
    Ok((host, ips))
}

async fn fetch_async(initial: String, limits: FetchLimits) -> Result<FetchOutcome, String> {
    let mut current = validate_fetch_url(&initial)?;
    let mut redirects = 0usize;
    loop {
        current = validate_fetch_url(current.as_str())?;
        let (domain, ips) = resolve_host_ips(&current).await?;
        if !limits.allow_private && ips.iter().any(|ip| !is_public_ip(*ip)) {
            return Err(format!(
                "URL hostname \"{domain}\" resolves to a non-public IP address"
            ));
        }
        let port = current.port_or_known_default().unwrap_or(80);
        let sock_addrs: Vec<SocketAddr> = ips.iter().map(|ip| SocketAddr::new(*ip, port)).collect();

        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::ACCEPT,
            reqwest::header::HeaderValue::from_static(
                "text/html,application/xhtml+xml,text/*;q=0.9,application/json;q=0.8",
            ),
        );
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(&domain, &sock_addrs)
            .default_headers(headers)
            .timeout(Duration::from_millis(limits.timeout_ms))
            .user_agent(FETCH_USER_AGENT)
            .build()
            .map_err(|e| format!("web fetch failed: {e}"))?;

        let resp = client.get(current.clone()).send().await.map_err(|e| {
            if e.is_timeout() {
                "web fetch timed out".to_string()
            } else {
                format!("web fetch failed: {e}")
            }
        })?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if redirects >= limits.max_redirects {
                return Err(format!(
                    "exceeded the maximum of {} redirects",
                    limits.max_redirects
                ));
            }
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    format!("redirect response (HTTP {status}) without a Location header")
                })?;
            let target = reqwest::Url::options()
                .base_url(Some(&current))
                .parse(loc)
                .map_err(|_| format!("invalid redirect Location \"{loc}\""))?;
            let validated_target = validate_fetch_url(target.as_str())?;
            if !same_origin(&validated_target, &current) {
                return Err(format!(
                    "cross-origin redirect to {} is not followed automatically; retry against that URL directly",
                    origin_of(&validated_target)
                ));
            }
            current = validated_target;
            redirects += 1;
            continue;
        }

        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let kind = classify_content_type(ct.as_deref()).ok_or_else(|| {
            format!(
                "unsupported content type \"{}\"",
                ct.as_deref().unwrap_or("unknown")
            )
        })?;
        parse_charset_supported(ct.as_deref())?;

        let cap_u64 = u64::try_from(limits.max_response_bytes).unwrap_or(u64::MAX);
        if let Some(cl) = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            if cl > cap_u64 {
                return Err(format!(
                    "response exceeds the maximum of {} bytes",
                    limits.max_response_bytes
                ));
            }
        }

        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut truncated_bytes = false;
        while let Some(item) = stream.next().await {
            let chunk = item.map_err(|e| {
                if e.is_timeout() {
                    "web fetch timed out".to_string()
                } else {
                    format!("web fetch failed: {e}")
                }
            })?;
            if buf.len().saturating_add(chunk.len()) > limits.max_response_bytes {
                let remain = limits.max_response_bytes.saturating_sub(buf.len());
                buf.extend_from_slice(&chunk[..remain.min(chunk.len())]);
                truncated_bytes = true;
                break;
            }
            buf.extend_from_slice(&chunk);
        }
        let decoded = String::from_utf8_lossy(&buf).into_owned();
        let truncated_chars = decoded.chars().count() > limits.max_body_chars;
        let content = if truncated_chars {
            take_chars(&decoded, limits.max_body_chars).to_string()
        } else {
            decoded
        };
        return Ok(FetchOutcome {
            url: current.to_string(),
            status_code: status,
            is_html: kind == "html",
            content,
            truncated: truncated_bytes || truncated_chars,
        });
    }
}

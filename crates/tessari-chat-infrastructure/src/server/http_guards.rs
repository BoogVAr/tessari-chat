//! Security guards for HTTP pipeline: auth comparison, rate limit and CORS preflight.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hyper::{HeaderMap, StatusCode};

use super::config::is_allowed_cors_origin;
use super::http::{http_response, BoxedBody};
use super::{ServerError, ServerResult, ServerSettings};

const RATE_WINDOW_SECS: u64 = 60;
type RateMap = HashMap<IpAddr, VecDeque<Instant>>;

pub fn rate_limit_with_retry(
    // bgv-allow(shared-map-lock): multi-key sliding-window eviction + stale cleanup need one consistent lock
    buckets: &Mutex<RateMap>,
    ip: IpAddr,
    limit_per_min: u64,
) -> Result<(), u64> {
    if limit_per_min == 0 {
        return Ok(());
    }
    let now = Instant::now();
    let window = Duration::from_secs(RATE_WINDOW_SECS);
    let mut map = lock_map(buckets);
    if map.len() > 2048 {
        map.retain(|_, q| {
            q.back()
                .map(|last| now.duration_since(*last) < window)
                .unwrap_or(false)
        });
    }
    let q = map.entry(ip).or_default();
    while let Some(front) = q.front() {
        if now.duration_since(*front) >= window {
            q.pop_front();
        } else {
            break;
        }
    }
    if u64::try_from(q.len()).unwrap_or(u64::MAX) >= limit_per_min {
        let retry = q
            .front()
            .map(|front| {
                window
                    .saturating_sub(now.duration_since(*front))
                    .as_secs()
                    .max(1)
            })
            .unwrap_or(RATE_WINDOW_SECS);
        return Err(retry);
    }
    q.push_back(now);
    Ok(())
}

fn lock_map(m: &Mutex<RateMap>) -> MutexGuard<'_, RateMap> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

pub fn is_authorized(headers: &HeaderMap, expected_key: &str) -> bool {
    if expected_key.is_empty() {
        return true;
    }
    if let Some(bearer) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
    {
        if ct_eq(bearer.as_bytes(), expected_key.as_bytes()) {
            return true;
        }
    }
    headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(|k| ct_eq(k.trim().as_bytes(), expected_key.as_bytes()))
        .unwrap_or(false)
}

pub fn preflight_response(
    headers: &HeaderMap,
    settings: &ServerSettings,
) -> ServerResult<http::Response<BoxedBody>> {
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    if let Some(o) = origin {
        if !is_allowed_cors_origin(o, settings) {
            return Err(ServerError::ForbiddenHost);
        }
    }
    let mut resp = http_response(StatusCode::NO_CONTENT, "application/json", Vec::new());
    let h = resp.headers_mut();
    h.insert(
        "access-control-allow-methods",
        http::HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    h.insert(
        "access-control-allow-headers",
        http::HeaderValue::from_static("Content-Type, Authorization, x-api-key, anthropic-version"),
    );
    if let Some(o) = origin {
        if let Ok(val) = http::HeaderValue::from_str(o) {
            h.insert("access-control-allow-origin", val);
        }
    }
    Ok(resp)
}

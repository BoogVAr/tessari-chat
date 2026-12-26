//! Shared HTTP client, bounded redacted error body and header application for cloud chat adapters.

use std::time::Duration;

use futures::StreamExt;
use tessari_chat_core::Error as CoreError;

use super::cloud_http::{redacted_excerpt, MAX_BODY_BYTES};

pub(crate) const CHAT_CONNECT_TIMEOUT_SECS: u64 = 20;
pub(crate) const CHAT_READ_TIMEOUT_SECS: u64 = 300;
const ERR_BODY_READ_TIMEOUT_SECS: u64 = 10;
const MAX_ERR_DETAIL_CHARS: usize = 300;

pub(crate) fn build_chat_client() -> Result<reqwest::Client, CoreError> {
    // No total request deadline: long reasoning streams are bounded by connect and
    // per-read timeouts instead of a fixed 300 s wall-clock budget that aborts
    // healthy long turns mid-body.
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(chat_connect_timeout_secs()));
    if let Some(secs) = chat_read_timeout_secs() {
        builder = builder.read_timeout(Duration::from_secs(secs));
    }
    if let Some(total) = chat_total_timeout_secs() {
        builder = builder.timeout(Duration::from_secs(total));
    }
    builder
        .build()
        .map_err(|e| CoreError::Engine(redacted_excerpt(&e.to_string(), "", MAX_ERR_DETAIL_CHARS)))
}

pub(crate) fn post_json_bytes(
    client: &reqwest::Client,
    url: &str,
    body: Vec<u8>,
    headers: &[(String, String)],
) -> reqwest::RequestBuilder {
    let mut rb = client.post(url).body(body);
    for (k, v) in headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    rb
}

pub(crate) async fn bounded_error_body_message(resp: reqwest::Response, api_key: &str) -> String {
    let status = resp.status();
    if status.is_redirection() {
        return format!(
            "cloud chat endpoint refused redirect (HTTP {status}); update base URL instead of following it"
        );
    }
    let read = async move {
        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        while buf.len() < MAX_BODY_BYTES {
            match stream.next().await {
                Some(Ok(chunk)) => {
                    let room = MAX_BODY_BYTES.saturating_sub(buf.len());
                    let take = chunk.len().min(room);
                    if let Some(slice) = chunk.get(..take) {
                        buf.extend_from_slice(slice);
                    }
                }
                Some(Err(e)) => return Err(e.to_string()),
                None => break,
            }
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    };
    let body_text =
        match tokio::time::timeout(Duration::from_secs(ERR_BODY_READ_TIMEOUT_SECS), read).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => format!("transport error while reading error body: {e}"),
            Err(_) => "timed out reading error body".to_string(),
        };
    redacted_excerpt(
        &format!("HTTP {status}: {body_text}"),
        api_key,
        MAX_ERR_DETAIL_CHARS,
    )
}

pub(crate) fn redact_core_err(err: CoreError, secret: &str) -> CoreError {
    match err {
        CoreError::Engine(msg) => {
            CoreError::Engine(redacted_excerpt(&msg, secret, MAX_ERR_DETAIL_CHARS))
        }
        CoreError::Validation(msg) => CoreError::Validation(msg),
        CoreError::ChatNotFound => CoreError::ChatNotFound,
    }
}

pub(crate) fn chat_total_timeout_secs() -> Option<u64> {
    None
}

pub(crate) fn chat_connect_timeout_secs() -> u64 {
    CHAT_CONNECT_TIMEOUT_SECS
}

pub(crate) fn chat_read_timeout_secs() -> Option<u64> {
    Some(CHAT_READ_TIMEOUT_SECS)
}

/// Formats an error with its `source()` chain so transport failures carry the
/// real cause (`tcp connect error`, `operation timed out`, `connection closed`)
/// instead of reqwest's top-level `error sending request for url (...)` alone.
pub(crate) fn transport_error_chain(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut cur = err.source();
    let mut hops = 0usize;
    while let Some(src) = cur {
        if hops >= 8 {
            break;
        }
        let seg = src.to_string();
        if !seg.trim().is_empty() && !text.contains(&seg) {
            text.push_str(": ");
            text.push_str(&seg);
        }
        cur = src.source();
        hops = hops.saturating_add(1);
    }
    text
}

/// Formats a reqwest transport error with its source chain and redacts the API key.
pub(crate) fn redacted_reqwest_error(
    err: &reqwest::Error,
    api_key: &str,
    max_chars: usize,
) -> CoreError {
    CoreError::Engine(redacted_excerpt(
        &transport_error_chain(err),
        api_key,
        max_chars,
    ))
}

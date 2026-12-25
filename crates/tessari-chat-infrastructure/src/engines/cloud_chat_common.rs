//! Shared HTTP client, bounded redacted error body and header application for cloud chat adapters.

use std::time::Duration;

use futures::StreamExt;
use tessari_chat_core::Error as CoreError;

use super::cloud_http::{redacted_excerpt, MAX_BODY_BYTES};

pub(crate) const CHAT_TOTAL_TIMEOUT_SECS: u64 = 300;
pub(crate) const CHAT_CONNECT_TIMEOUT_SECS: u64 = 10;
const ERR_BODY_READ_TIMEOUT_SECS: u64 = 10;
const MAX_ERR_DETAIL_CHARS: usize = 300;

pub(crate) fn build_chat_client() -> Result<reqwest::Client, CoreError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(CHAT_TOTAL_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(CHAT_CONNECT_TIMEOUT_SECS))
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

//! Minimal bounded HTTP/1.1 callback request reader and non-reflecting HTML response writer.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::error::{McpError, McpResult};

const MAX_CALLBACK_HEAD_BYTES: usize = 16 * 1024;
const PER_CONN_HEADER_TIMEOUT: Duration = Duration::from_millis(500);

/// Reads one GET request target (`/path?query`) with byte cap and per-connection timeout.
pub(super) async fn read_callback_target(stream: &mut tokio::net::TcpStream) -> McpResult<String> {
    let fut = async {
        let mut buf = Vec::with_capacity(512);
        let mut one = [0_u8; 1];
        loop {
            let n = stream
                .read(&mut one)
                .await
                .map_err(|_| McpError::Protocol {
                    reason: "callback socket read failed".to_string(),
                })?;
            if n == 0 {
                return Err(McpError::Protocol {
                    reason: "callback EOF before headers complete".to_string(),
                });
            }
            buf.push(one[0]);
            if buf.len() > MAX_CALLBACK_HEAD_BYTES {
                return Err(McpError::FrameTooLarge {
                    size: buf.len(),
                    limit: MAX_CALLBACK_HEAD_BYTES,
                });
            }
            if buf.ends_with(b"\r\n\r\n") || buf.ends_with(b"\n\n") {
                break;
            }
        }
        let head = String::from_utf8(buf).map_err(|_| McpError::Protocol {
            reason: "callback request headers not UTF-8".to_string(),
        })?;
        let first_line = head.split(['\r', '\n']).next().unwrap_or("");
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        if method != "GET" || !target.starts_with('/') {
            return Err(McpError::Protocol {
                reason: "callback request must be GET to local path".to_string(),
            });
        }
        Ok(target.to_string())
    };
    tokio::time::timeout(PER_CONN_HEADER_TIMEOUT, fut)
        .await
        .map_err(|_| McpError::Timeout {
            method: "oauth_callback_read".to_string(),
            timeout_ms: 500,
        })?
}

/// Writes a minimal `Connection: close` response with no-store cache header and no reflected params.
pub(super) async fn write_html_response(
    mut stream: tokio::net::TcpStream,
    status: u16,
    body: &str,
) {
    let phrase = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Response",
    };
    let msg = format!(
        "HTTP/1.1 {status} {phrase}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let fut = async {
        let _ = stream.write_all(msg.as_bytes()).await;
        let _ = stream.flush().await;
        let _ = stream.shutdown().await;
    };
    let _ = tokio::time::timeout(Duration::from_millis(500), fut).await;
}

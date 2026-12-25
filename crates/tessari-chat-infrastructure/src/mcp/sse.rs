//! Pure incremental Server-Sent Events parser (Streamable HTTP POST responses).

use super::error::{McpError, McpResult};

/// Maximum accumulated incomplete SSE buffer in bytes (16 MiB).
pub const MAX_SSE_BUFFER_BYTES: usize = 16 * 1024 * 1024;

/// One dispatched SSE event block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// Event type (`None` means default `message`).
    pub event: Option<String>,
    /// Concatenated `data:` field values joined by `\n`.
    pub data: String,
}

/// Incremental SSE decoder; feed arbitrary network byte chunks.
#[derive(Default)]
pub struct SseDecoder {
    buf: Vec<u8>,
    data_lines: Vec<String>,
    event_name: Option<String>,
}

impl SseDecoder {
    /// Creates an empty decoder.
    pub fn new() -> Self {
        Self::default()
    }

    fn feed_line(&mut self, line: &[u8], out: &mut Vec<SseEvent>) {
        let line = if line.last() == Some(&b'\r') {
            &line[..line.len() - 1]
        } else {
            line
        };
        if line.is_empty() {
            if !self.data_lines.is_empty() {
                let data = std::mem::take(&mut self.data_lines).join("\n");
                let event = self.event_name.take();
                out.push(SseEvent { event, data });
            } else {
                self.event_name = None;
            }
            return;
        }
        if line[0] == b':' {
            // SSE comment / keep-alive heartbeat line -> ignored.
            return;
        }
        let (field_bytes, val_bytes) = match line.iter().position(|&b| b == b':') {
            Some(idx) => {
                let f = &line[..idx];
                let mut v = &line[idx + 1..];
                if v.first() == Some(&b' ') {
                    v = &v[1..];
                }
                (f, v)
            }
            None => (line, &[][..]),
        };
        let Ok(field) = std::str::from_utf8(field_bytes) else {
            return;
        };
        let Ok(val) = std::str::from_utf8(val_bytes) else {
            return;
        };
        match field {
            "data" => self.data_lines.push(val.to_string()),
            "event" => {
                self.event_name = if val.is_empty() {
                    None
                } else {
                    Some(val.to_string())
                };
            }
            _ => {} // `id`, `retry` and extension fields unused by our client
        }
    }

    /// Appends a byte chunk and returns every complete event now available.
    pub fn push(&mut self, chunk: &[u8]) -> McpResult<Vec<SseEvent>> {
        self.buf.extend_from_slice(chunk);
        if self.buf.len() > MAX_SSE_BUFFER_BYTES {
            let size = self.buf.len();
            self.buf.clear();
            self.data_lines.clear();
            self.event_name = None;
            return Err(McpError::FrameTooLarge {
                size,
                limit: MAX_SSE_BUFFER_BYTES,
            });
        }
        let mut out = Vec::new();
        let mut consumed = 0_usize;
        while let Some(rel) = self.buf[consumed..].iter().position(|&b| b == b'\n') {
            let end = consumed + rel;
            let line_copy = self.buf[consumed..end].to_vec();
            consumed = end + 1;
            self.feed_line(&line_copy, &mut out);
        }
        if consumed > 0 {
            self.buf.drain(..consumed);
        }
        Ok(out)
    }

    /// Ends the stream, discarding any unterminated trailing event per SSE rules.
    pub fn finish(&mut self) -> McpResult<Vec<SseEvent>> {
        self.buf.clear();
        self.data_lines.clear();
        self.event_name = None;
        Ok(Vec::new())
    }
}

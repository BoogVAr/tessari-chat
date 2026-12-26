//! Minimal server-sent-events parsing over raw bytes (incremental).

/// One SSE event: named fields, multi-line data joined by newlines.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SseEvent {
    /// `data:` payload (lines joined).
    pub data: String,
}

/// Maximum incomplete trailing line buffer before dropping it (16 MiB, matching `mcp/sse.rs`).
const MAX_SSE_BUFFER_BYTES: usize = 16 * 1024 * 1024;

/// Incremental SSE parser: feed bytes, drain complete events.
#[derive(Default)]
pub(crate) struct SseParser {
    buffer: Vec<u8>,
    data_lines: Vec<String>,
}

impl SseParser {
    /// Creates an empty parser.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn feed_line(&mut self, line: &[u8], out: &mut Vec<SseEvent>) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            if !self.data_lines.is_empty() {
                let data = std::mem::take(&mut self.data_lines).join("\n");
                out.push(SseEvent { data });
            }
            return;
        }
        if let Some(value) = line.strip_prefix(b"data:") {
            let value = value.strip_prefix(b" ").unwrap_or(value);
            self.data_lines
                .push(String::from_utf8_lossy(value).into_owned());
        }
    }

    /// Feeds raw bytes; returns every event completed by them, in order.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut consumed = 0_usize;
        while let Some(rel) = self.buffer[consumed..].iter().position(|b| *b == b'\n') {
            let end = consumed + rel;
            let line = self.buffer[consumed..end].to_vec();
            consumed = end + 1;
            self.feed_line(&line, &mut events);
        }
        if consumed > 0 {
            self.buffer.drain(..consumed);
        }
        if self.buffer.len() > MAX_SSE_BUFFER_BYTES {
            self.buffer.clear();
            self.data_lines.clear();
        }
        events
    }

    /// Flushes the tail at stream end (an unterminated final event, if any).
    pub(crate) fn finish(&mut self) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if !self.buffer.is_empty() {
            let tail = std::mem::take(&mut self.buffer);
            self.feed_line(&tail, &mut events);
        }
        if !self.data_lines.is_empty() {
            let data = std::mem::take(&mut self.data_lines).join("\n");
            events.push(SseEvent { data });
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events_split_across_feeds() {
        let mut parser = SseParser::new();
        let first = parser.feed(b"data: {\"a\":1}\n\ndata: {\"b");
        assert_eq!(
            first,
            vec![SseEvent {
                data: "{\"a\":1}".to_string()
            }]
        );
        let second = parser.feed(b"\":2}\n\n");
        assert_eq!(
            second,
            vec![SseEvent {
                data: "{\"b\":2}".to_string()
            }]
        );
    }

    #[test]
    fn handles_crlf_and_ignores_comments() {
        let mut parser = SseParser::new();
        let events = parser.feed(b": comment\r\ndata: one\r\n\r\n");
        assert_eq!(
            events,
            vec![SseEvent {
                data: "one".to_string()
            }]
        );
    }

    #[test]
    fn finish_flushes_unterminated_tail() {
        let mut parser = SseParser::new();
        assert!(parser.feed(b"data: tail").is_empty());
        assert_eq!(
            parser.finish(),
            vec![SseEvent {
                data: "tail".to_string()
            }]
        );
    }

    #[test]
    fn finish_drops_empty_tail() {
        let mut parser = SseParser::new();
        parser.feed(b"data: x\n\n").len();
        assert!(parser.finish().is_empty());
    }

    #[test]
    fn crlf_multiline_data_joined_into_one_event() {
        let mut parser = SseParser::new();
        let events = parser.feed(b"data: {\"a\":1}\r\ndata: {\"b\":2}\r\n\r\n");
        assert_eq!(
            events,
            vec![SseEvent {
                data: "{\"a\":1}\n{\"b\":2}".to_string()
            }]
        );
    }

    #[test]
    fn single_crlf_line_boundary_does_not_emit_before_blank_line() {
        let mut parser = SseParser::new();
        let first = parser.feed(b"data: {\"a\":1}\r\n");
        assert!(
            first.is_empty(),
            "single CRLF line is not an event boundary"
        );
        let second = parser.feed(b"\r\n");
        assert_eq!(
            second,
            vec![SseEvent {
                data: "{\"a\":1}".to_string()
            }]
        );
    }

    #[test]
    fn oversized_unterminated_line_cleared_without_panic_and_recovers() {
        let cap: usize = 16 * 1024 * 1024;
        let mut parser = SseParser::new();
        let out = parser.feed(&vec![b'a'; cap + 16]);
        assert!(out.is_empty());
        assert!(
            parser.buffer.len() <= cap,
            "incomplete buffer must stay bounded by cap"
        );
        assert_eq!(
            parser.feed(b"data: ok\n\n"),
            vec![SseEvent {
                data: "ok".to_string()
            }]
        );
    }
}

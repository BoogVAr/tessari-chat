//! Minimal server-sent-events parsing over raw bytes (incremental).

/// One SSE event: named fields, multi-line data joined by newlines.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SseEvent {
    /// `data:` payload (lines joined).
    pub data: String,
}

/// Incremental SSE parser: feed bytes, drain complete events.
#[derive(Default)]
pub(crate) struct SseParser {
    buffer: Vec<u8>,
}

impl SseParser {
    /// Creates an empty parser.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes; returns every event completed by them, in order.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        loop {
            // Events end with a blank line; find the first "\n\n" (or \r\n\r\n normalized).
            let normalized: Vec<u8> = self
                .buffer
                .iter()
                .map(|byte| if *byte == b'\r' { b'\n' } else { *byte })
                .collect();
            let Some(end) = find_double_newline(&normalized) else {
                break;
            };
            let raw = normalized[..end].to_vec();
            self.buffer = normalized[end + 2..].to_vec();
            if let Some(event) = parse_event(&raw) {
                events.push(event);
            }
        }
        events
    }

    /// Flushes the tail at stream end (an unterminated final event, if any).
    pub(crate) fn finish(&mut self) -> Vec<SseEvent> {
        let normalized: Vec<u8> = self
            .buffer
            .iter()
            .map(|byte| if *byte == b'\r' { b'\n' } else { *byte })
            .collect();
        self.buffer.clear();
        match parse_event(&normalized) {
            Some(event) => vec![event],
            None => Vec::new(),
        }
    }
}

fn find_double_newline(bytes: &[u8]) -> Option<usize> {
    bytes.windows(2).position(|window| window == *b"\n\n")
}

fn parse_event(raw: &[u8]) -> Option<SseEvent> {
    if raw.is_empty() {
        return None;
    }
    let mut data_lines = Vec::new();
    for line in raw.split(|byte| *byte == b'\n') {
        if let Some(value) = line.strip_prefix(b"data:") {
            let value = value.strip_prefix(b" ").unwrap_or(value);
            data_lines.push(String::from_utf8_lossy(value).into_owned());
        }
    }
    if data_lines.is_empty() {
        None
    } else {
        Some(SseEvent {
            data: data_lines.join("\n"),
        })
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
}

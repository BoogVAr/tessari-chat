//! Incremental live draft of a streamed tool call (bytes, lines, target, tail).

use std::collections::VecDeque;

const TARGET_KEYS: &[&str] = &["file_path", "path", "filePath", "url"];
const BODY_KEYS: &[&str] = &[
    "content",
    "new_string",
    "new_str",
    "text",
    "code",
    "body",
    "command",
    "file_text",
];
const TAIL_CHAR_CAP: usize = 1800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingKey {
    None,
    Target,
    Body,
}

#[derive(Debug, Clone)]
enum ScanState {
    Outside { after_colon: bool },
    Key { raw: String, escaped: bool },
    SkipValue { escaped: bool },
    TargetValue { raw: String, escaped: bool },
    BodyValue,
}

/// Bounded live tracker of one streaming tool-call `arguments` payload.
///
/// Pure single-pass FSM: each streamed character is processed once (no re-parse
/// of accumulated JSON per fragment). `bytes` and `lines` measure the unescaped
/// UTF-8 body argument (`content`/`new_string`/`command`/...), `target` the file
/// path (`file_path`/`path`/`filePath`/`url`); retained memory is bounded
/// independently of file size.
#[derive(Debug, Clone)]
pub struct ToolDraft {
    id: String,
    name: String,
    state: ScanState,
    pending_key: PendingKey,
    target: String,
    body_bytes: u64,
    body_newlines: u64,
    body_ends_nl: bool,
    body_nonempty: bool,
    tail_chars: VecDeque<char>,
    tail_utf8_bytes: usize,
    esc_buf: String,
    high_surrogate: Option<u32>,
}

impl ToolDraft {
    /// Creates a tracker for one tool call stream index.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: String::new(),
            state: ScanState::Outside { after_colon: false },
            pending_key: PendingKey::None,
            target: String::new(),
            body_bytes: 0,
            body_newlines: 0,
            body_ends_nl: false,
            body_nonempty: false,
            tail_chars: VecDeque::with_capacity(TAIL_CHAR_CAP),
            tail_utf8_bytes: 0,
            esc_buf: String::with_capacity(6),
            high_surrogate: None,
        }
    }

    /// Sets the current concatenated tool name (idempotent for full-name snapshots).
    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
    }

    /// Appends one streamed JSON `arguments` fragment.
    pub fn add(&mut self, piece: &str) {
        for c in piece.chars() {
            match self.state.clone() {
                ScanState::Outside { after_colon } => match c {
                    ':' if !after_colon => {
                        self.state = ScanState::Outside { after_colon: true };
                    }
                    '"' if after_colon => match self.pending_key {
                        PendingKey::Body => self.state = ScanState::BodyValue,
                        PendingKey::Target => {
                            self.state = ScanState::TargetValue {
                                raw: String::new(),
                                escaped: false,
                            };
                        }
                        _ => self.state = ScanState::SkipValue { escaped: false },
                    },
                    '"' => {
                        self.state = ScanState::Key {
                            raw: String::new(),
                            escaped: false,
                        };
                    }
                    c if !c.is_whitespace() => {
                        self.pending_key = PendingKey::None;
                        self.state = ScanState::Outside { after_colon: false };
                    }
                    _ => {}
                },
                ScanState::Key { mut raw, escaped } => {
                    if c == '"' && !escaped {
                        self.pending_key = key_kind(&raw);
                        self.state = ScanState::Outside { after_colon: false };
                    } else {
                        if raw.chars().count() < 64 {
                            raw.push(c);
                        }
                        let next_escaped = c == '\\' && !escaped;
                        self.state = ScanState::Key {
                            raw,
                            escaped: next_escaped,
                        };
                    }
                }
                ScanState::SkipValue { escaped } => {
                    if c == '"' && !escaped {
                        self.pending_key = PendingKey::None;
                        self.state = ScanState::Outside { after_colon: false };
                    } else {
                        let next_escaped = c == '\\' && !escaped;
                        self.state = ScanState::SkipValue {
                            escaped: next_escaped,
                        };
                    }
                }
                ScanState::TargetValue { mut raw, escaped } => {
                    if c == '"' && !escaped {
                        if self.target.is_empty() {
                            self.target = unescape_json_fragment(&raw);
                        }
                        self.pending_key = PendingKey::None;
                        self.state = ScanState::Outside { after_colon: false };
                    } else {
                        if raw.len() < 1024 {
                            raw.push(c);
                        }
                        let next_escaped = c == '\\' && !escaped;
                        self.state = ScanState::TargetValue {
                            raw,
                            escaped: next_escaped,
                        };
                    }
                }
                ScanState::BodyValue => {
                    if !self.feed_body_char(c) {
                        self.pending_key = PendingKey::None;
                        self.state = ScanState::Outside { after_colon: false };
                    }
                }
            }
        }
    }

    fn feed_body_char(&mut self, c: char) -> bool {
        if self.esc_buf.is_empty() {
            if c == '\\' {
                self.esc_buf.push('\\');
                return true;
            }
            if c == '"' {
                return false;
            }
            self.push_body_char(c);
            return true;
        }
        self.esc_buf.push(c);
        if self.esc_buf.starts_with("\\u") {
            if self.esc_buf.len() < 6 {
                return true;
            }
            let hex = &self.esc_buf[2..6];
            let code = u32::from_str_radix(hex, 16).ok();
            self.esc_buf.clear();
            match code {
                Some(v) if (0xD800..=0xDBFF).contains(&v) => {
                    self.high_surrogate = Some(v);
                }
                Some(v) if (0xDC00..=0xDFFF).contains(&v) => {
                    if let Some(high) = self.high_surrogate.take() {
                        let combined = 0x10000 + ((high - 0xD800) << 10) + (v - 0xDC00);
                        if let Some(ch) = char::from_u32(combined) {
                            self.push_body_char(ch);
                        }
                    }
                }
                Some(v) => {
                    self.high_surrogate = None;
                    if let Some(ch) = char::from_u32(v) {
                        self.push_body_char(ch);
                    }
                }
                None => {
                    self.high_surrogate = None;
                }
            }
            return true;
        }
        let code = self.esc_buf.as_bytes().get(1).copied().unwrap_or_default();
        self.esc_buf.clear();
        self.high_surrogate = None;
        match code {
            b'n' => self.push_body_char('\n'),
            b't' => self.push_body_char('\t'),
            b'r' => self.push_body_char('\r'),
            b'b' => self.push_body_char('\u{8}'),
            b'f' => self.push_body_char('\u{c}'),
            _ => self.push_body_char(char::from(code)),
        }
        true
    }

    fn push_body_char(&mut self, c: char) {
        let w = u64::try_from(c.len_utf8()).unwrap_or(4);
        self.body_bytes = self.body_bytes.saturating_add(w);
        self.body_nonempty = true;
        if c == '\n' {
            self.body_newlines = self.body_newlines.saturating_add(1);
            self.body_ends_nl = true;
        } else {
            self.body_ends_nl = false;
        }
        let char_bytes = c.len_utf8();
        while self.tail_chars.len() >= TAIL_CHAR_CAP
            || self.tail_utf8_bytes.saturating_add(char_bytes) > 2400
        {
            if let Some(popped) = self.tail_chars.pop_front() {
                self.tail_utf8_bytes = self.tail_utf8_bytes.saturating_sub(popped.len_utf8());
            } else {
                break;
            }
        }
        self.tail_utf8_bytes = self.tail_utf8_bytes.saturating_add(char_bytes);
        self.tail_chars.push_back(c);
    }

    /// Tool call id (as known so far).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Tool name (as known so far).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Target file path (or url target) once extracted.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// UTF-8 byte count of the unescaped body text streamed so far.
    pub fn bytes(&self) -> u64 {
        self.body_bytes
    }

    /// Number of lines of unescaped body text streamed so far (empty body = 0).
    pub fn lines(&self) -> u64 {
        if !self.body_nonempty {
            0
        } else {
            self.body_newlines
                .saturating_add(if self.body_ends_nl { 0 } else { 1 })
        }
    }

    /// Last up to `max` characters of the unescaped body text so far.
    pub fn preview(&self, max: usize) -> String {
        let total = self.tail_chars.len();
        let skip = total.saturating_sub(max);
        self.tail_chars.iter().skip(skip).collect()
    }

    /// Last `count` readable non-blank lines (each at most 160 chars), or empty
    /// when the tail is short/non-wordy/non-printable (Strata `draftTail` rule).
    pub fn tail_lines(&self, count: usize) -> Vec<String> {
        let expanded = self.preview(1600).replace('\t', "  ");
        let non_blank: Vec<&str> = expanded
            .lines()
            .map(|l| l.trim_end())
            .filter(|l| !l.trim().is_empty())
            .collect();
        let start = non_blank.len().saturating_sub(count);
        let lines: Vec<String> = non_blank[start..]
            .iter()
            .map(|l| l.chars().take(160).collect())
            .collect();
        let joined: String = lines.concat();
        let total = joined.chars().count();
        if total < 12 {
            return Vec::new();
        }
        let printable = joined
            .chars()
            .filter(|c| *c >= ' ' && *c != '\u{7f}')
            .count();
        if printable.saturating_mul(100) <= total.saturating_mul(95) {
            return Vec::new();
        }
        let mut words = 0usize;
        let mut run = 0usize;
        for ch in joined.chars() {
            if ch.is_alphabetic() {
                run = run.saturating_add(1);
            } else {
                if run >= 2 {
                    words = words.saturating_add(1);
                }
                run = 0;
            }
        }
        if run >= 2 {
            words = words.saturating_add(1);
        }
        if words < 2 {
            return Vec::new();
        }
        lines
    }

    /// Total retained memory size estimate in bytes (bounded < 12 KB).
    pub fn retained_bytes(&self) -> usize {
        let tail_cap = self
            .tail_chars
            .capacity()
            .saturating_mul(std::mem::size_of::<char>());
        tail_cap
            .saturating_add(self.id.capacity())
            .saturating_add(self.name.capacity())
            .saturating_add(self.target.capacity())
            .saturating_add(self.esc_buf.capacity())
            .saturating_add(256)
    }
}

fn key_kind(raw: &str) -> PendingKey {
    if TARGET_KEYS.contains(&raw) {
        PendingKey::Target
    } else if BODY_KEYS.contains(&raw) {
        PendingKey::Body
    } else {
        PendingKey::None
    }
}

fn unescape_json_fragment(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('/') => out.push('/'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Human size label like Strata `draftSize`: 0 -> "0 KB", <100 -> "N B",
/// <10000 -> "X.X KB", else rounded KB (thousands, integer math, no float casts).
pub fn format_draft_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 KB".to_string();
    }
    if bytes < 100 {
        return format!("{bytes} B");
    }
    if bytes >= 10_000 {
        let kb = bytes.saturating_add(500) / 1000;
        return format!("{kb} KB");
    }
    let tenths = bytes.saturating_add(50) / 100;
    let whole = tenths / 10;
    let frac = tenths % 10;
    format!("{whole}.{frac} KB")
}

#[cfg(test)]
mod tests;

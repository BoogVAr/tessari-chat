//! Bounded PTY scrollback ring and settle outcome helpers (pure logic, unit-testable).

use std::time::Instant;

use super::terminal_types::{
    SessionStatus, MAX_READ_BYTES, SCROLLBACK_LINES, SCROLLBACK_MAX_BYTES,
};

pub struct PtyState {
    pub buf: Vec<u8>,
    pub dropped_bytes: u64,
    pub total_pushed: u64,
    pub truncated: bool,
    pub last_output: Instant,
    pub exited: Option<SessionStatus>,
    pub closing: bool,
    pub active_send: bool,
    pub terminated: bool,
}

impl Default for PtyState {
    fn default() -> Self {
        Self {
            buf: Vec::new(),
            dropped_bytes: 0,
            total_pushed: 0,
            truncated: false,
            last_output: Instant::now(),
            exited: None,
            closing: false,
            active_send: false,
            terminated: false,
        }
    }
}

pub fn trim_scrollback(st: &mut PtyState) {
    if st.buf.len() > SCROLLBACK_MAX_BYTES {
        let excess = st.buf.len() - SCROLLBACK_MAX_BYTES;
        st.buf.drain(..excess);
        st.dropped_bytes = st
            .dropped_bytes
            .saturating_add(u64::try_from(excess).unwrap_or(0));
        st.truncated = true;
    }
    let nl = st
        .buf
        .iter()
        .filter(|b| **b == b'\n')
        .take(SCROLLBACK_LINES + 1)
        .count();
    if nl > SCROLLBACK_LINES {
        let mut seen = 0usize;
        let mut cut = 0usize;
        for (i, b) in st.buf.iter().enumerate() {
            if *b == b'\n' {
                seen += 1;
                if seen > SCROLLBACK_LINES {
                    cut = i + 1;
                    break;
                }
            }
        }
        if cut > 0 {
            st.buf.drain(..cut);
            st.dropped_bytes = st
                .dropped_bytes
                .saturating_add(u64::try_from(cut).unwrap_or(0));
            st.truncated = true;
        }
    }
}

#[derive(Debug, Clone)]
pub struct SendOutcome {
    pub viewport: String,
    pub wait_reason: String,
    pub status: SessionStatus,
    pub truncated: bool,
    pub cancelled: bool,
}

pub struct BgSendJob {
    pub jobs: std::sync::Arc<super::jobs::JobRegistry>,
    pub job_id: String,
}

pub fn build_outcome(
    slice: &[u8],
    reason: &str,
    status: SessionStatus,
    cancelled: bool,
) -> SendOutcome {
    let text = String::from_utf8_lossy(slice);
    let (bounded, trimmed) = super::terminal_types::utf8_tail_bounded(&text, MAX_READ_BYTES);
    SendOutcome {
        viewport: bounded,
        wait_reason: reason.to_string(),
        status,
        truncated: slice.len() > MAX_READ_BYTES || trimmed,
        cancelled,
    }
}

pub fn send_detail(out: &SendOutcome) -> String {
    match &out.status {
        SessionStatus::Running => format!("wait: {}", out.wait_reason),
        SessionStatus::Exited { code, signal } => {
            let tail = match code {
                Some(c) => c.to_string(),
                None => signal.clone().unwrap_or_else(|| "unknown".to_string()),
            };
            format!("session exited: {tail}")
        }
    }
}

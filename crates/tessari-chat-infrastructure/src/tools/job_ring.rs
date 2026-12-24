//! Bounded ring buffer for a background job's live output chunks (dsh-jobs-local retain budgets).

use std::collections::VecDeque;

pub(crate) const RETAIN_BYTES: u64 = 256 * 1024;
pub(crate) const SETTLED_RETAIN_BYTES: u64 = 16 * 1024;

#[derive(Debug)]
pub(crate) struct RingChunk {
    is_stderr: bool,
    bytes: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct Ring {
    chunks: VecDeque<RingChunk>,
    pub(crate) total: u64,
    retained: u64,
}

impl Ring {
    fn earliest(&self) -> u64 {
        self.total.saturating_sub(self.retained)
    }

    pub(crate) fn push(&mut self, is_stderr: bool, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let len = u64::try_from(bytes.len()).unwrap_or(0);
        self.total = self.total.saturating_add(len);
        self.retained = self.retained.saturating_add(len);
        self.chunks.push_back(RingChunk {
            is_stderr,
            bytes: bytes.to_vec(),
        });
        self.trim(RETAIN_BYTES);
    }

    pub(crate) fn trim(&mut self, target: u64) {
        while self.retained > target {
            let Some(front) = self.chunks.front_mut() else {
                break;
            };
            let flen = u64::try_from(front.bytes.len()).unwrap_or(0);
            let drop_bytes = (self.retained - target).min(flen);
            let n = usize::try_from(drop_bytes).unwrap_or(0);
            if n >= front.bytes.len() {
                self.chunks.pop_front();
            } else {
                front.bytes.drain(..n);
            }
            self.retained = self.retained.saturating_sub(drop_bytes);
        }
    }

    pub(crate) fn read_from(&self, cursor: u64) -> (String, String, u64, bool) {
        let lossy = cursor < self.earliest();
        let mut pos = self.earliest();
        let mut out = String::new();
        let mut err = String::new();
        for chunk in &self.chunks {
            let clen = u64::try_from(chunk.bytes.len()).unwrap_or(0);
            let cend = pos.saturating_add(clen);
            let s = cursor.max(pos);
            if cend > s {
                let i0 = usize::try_from(s - pos).unwrap_or(0).min(chunk.bytes.len());
                let i1 = usize::try_from(cend - pos)
                    .unwrap_or(chunk.bytes.len())
                    .min(chunk.bytes.len());
                let text = String::from_utf8_lossy(&chunk.bytes[i0..i1]);
                if chunk.is_stderr {
                    err.push_str(&text);
                } else {
                    out.push_str(&text);
                }
            }
            pos = cend;
        }
        (out, err, self.total, lossy)
    }
}

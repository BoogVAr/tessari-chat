//! Bounded request telemetry ring and activity counters.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const RING_CAPACITY: usize = 500;
const PREVIEW_CHARS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Active,
    Done,
    Error,
}

impl RequestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Done => "done",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestFilter {
    #[default]
    All,
    Active,
    Done,
    Errors,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequestRecord {
    pub seq: u64,
    pub endpoint: String,
    pub client: String,
    pub model: String,
    pub status: RequestStatus,
    pub started_millis: u64,
    pub latency_ms: u64,
    pub ttft_ms: Option<u64>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub prompt_preview: String,
    pub reply_preview: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ActivityStats {
    pub in_flight: u64,
    pub requests: u64,
    pub completed: u64,
    pub errors: u64,
    pub avg_latency_ms: f64,
    pub throughput_tps: f64,
}

#[derive(Default)]
struct TelemetryInner {
    next_seq: u64,
    records: VecDeque<RequestRecord>,
    in_flight: u64,
    requests: u64,
    completed: u64,
    errors: u64,
    completed_latency_ms: u64,
    completed_tokens: u64,
}

impl TelemetryInner {
    fn stats(&self) -> ActivityStats {
        let avg_latency_ms = if self.completed > 0 {
            (self.completed_latency_ms as f64) / (self.completed as f64)
        } else {
            0.0
        };
        let throughput_tps = if self.completed_latency_ms > 0 {
            (self.completed_tokens as f64) / ((self.completed_latency_ms as f64) / 1000.0)
        } else {
            0.0
        };
        ActivityStats {
            in_flight: self.in_flight,
            requests: self.requests,
            completed: self.completed,
            errors: self.errors,
            avg_latency_ms,
            throughput_tps,
        }
    }
}

pub struct RequestTelemetry {
    // Single short sync mutex: serializes ring + counter updates atomically and is never held across await.
    state: Mutex<TelemetryInner>,
}

impl RequestTelemetry {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(TelemetryInner::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, TelemetryInner> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn begin(
        self: &Arc<Self>,
        endpoint: &str,
        client: &str,
        model: &str,
        prompt: &str,
        secret: Option<&str>,
    ) -> TelemetryGuard {
        let mut inner = self.lock();
        inner.next_seq = inner.next_seq.saturating_add(1);
        let seq = inner.next_seq;
        inner.in_flight = inner.in_flight.saturating_add(1);
        inner.requests = inner.requests.saturating_add(1);
        inner.records.push_front(RequestRecord {
            seq,
            endpoint: endpoint.to_string(),
            client: client.to_string(),
            model: model.to_string(),
            status: RequestStatus::Active,
            started_millis: now_millis(),
            latency_ms: 0,
            ttft_ms: None,
            prompt_tokens: 0,
            completion_tokens: 0,
            prompt_preview: preview(&redact(prompt, secret)),
            reply_preview: String::new(),
            error: None,
        });
        while inner.records.len() > RING_CAPACITY {
            inner.records.pop_back();
        }
        TelemetryGuard {
            tel: Arc::clone(self),
            seq,
            done: false,
        }
    }

    pub fn snapshot(
        &self,
        filter: RequestFilter,
        query: &str,
    ) -> (ActivityStats, Vec<RequestRecord>) {
        let inner = self.lock();
        let stats = inner.stats();
        let q = query.trim().to_ascii_lowercase();
        let rows = inner
            .records
            .iter()
            .filter(|r| match filter {
                RequestFilter::All => true,
                RequestFilter::Active => r.status == RequestStatus::Active,
                RequestFilter::Done => r.status == RequestStatus::Done,
                RequestFilter::Errors => r.status == RequestStatus::Error,
            })
            .filter(|r| {
                q.is_empty()
                    || r.prompt_preview.to_ascii_lowercase().contains(&q)
                    || r.reply_preview.to_ascii_lowercase().contains(&q)
                    || r.error
                        .as_deref()
                        .map(|e| e.to_ascii_lowercase().contains(&q))
                        .unwrap_or(false)
                    || r.model.to_ascii_lowercase().contains(&q)
                    || r.client.to_ascii_lowercase().contains(&q)
                    || r.seq.to_string() == q
            })
            .cloned()
            .collect();
        (stats, rows)
    }

    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.records.clear();
        inner.next_seq = 0;
        inner.requests = 0;
        inner.completed = 0;
        inner.errors = 0;
        inner.completed_latency_ms = 0;
        inner.completed_tokens = 0;
    }
}

pub struct TelemetryGuard {
    tel: Arc<RequestTelemetry>,
    seq: u64,
    done: bool,
}

impl TelemetryGuard {
    pub fn complete(
        mut self,
        prompt_tokens: u64,
        completion_tokens: u64,
        latency_ms: u64,
        ttft_ms: Option<u64>,
        reply: &str,
        secret: Option<&str>,
    ) {
        self.done = true;
        let mut inner = self.tel.lock();
        inner.in_flight = inner.in_flight.saturating_sub(1);
        inner.completed = inner.completed.saturating_add(1);
        inner.completed_latency_ms = inner.completed_latency_ms.saturating_add(latency_ms);
        inner.completed_tokens = inner.completed_tokens.saturating_add(completion_tokens);
        if let Some(row) = inner.records.iter_mut().find(|r| r.seq == self.seq) {
            row.status = RequestStatus::Done;
            row.latency_ms = latency_ms;
            row.ttft_ms = ttft_ms;
            row.prompt_tokens = prompt_tokens;
            row.completion_tokens = completion_tokens;
            row.reply_preview = preview(&redact(reply, secret));
        }
    }

    pub fn fail(mut self, message: &str, latency_ms: u64, secret: Option<&str>) {
        self.done = true;
        let mut inner = self.tel.lock();
        inner.in_flight = inner.in_flight.saturating_sub(1);
        inner.errors = inner.errors.saturating_add(1);
        if let Some(row) = inner.records.iter_mut().find(|r| r.seq == self.seq) {
            row.status = RequestStatus::Error;
            row.latency_ms = latency_ms;
            row.error = Some(redact(message, secret));
        }
    }
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let mut inner = self.tel.lock();
        inner.in_flight = inner.in_flight.saturating_sub(1);
        inner.errors = inner.errors.saturating_add(1);
        // Aborted streams leave no half-open detail row; the cumulative error counter keeps them.
        inner.records.retain(|r| r.seq != self.seq);
    }
}

fn redact(text: &str, secret: Option<&str>) -> String {
    match secret.filter(|s| !s.is_empty()) {
        Some(s) => text.replace(s, "[redacted]"),
        None => text.to_string(),
    }
}

fn preview(text: &str) -> String {
    text.chars().take(PREVIEW_CHARS).collect()
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

impl Default for RequestTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

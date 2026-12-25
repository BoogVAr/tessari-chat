//! External and shutdown job helpers implemented on `JobRegistry`.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::{JobRecord, JobRegistry, JobStatus};

impl JobRegistry {
    pub fn kill_all_running_for_shutdown(&self) -> usize {
        let pgids: Vec<Option<u32>> = {
            let mut jobs = self.lock();
            let mut out = Vec::new();
            for job in jobs.iter_mut() {
                if job.status.is_terminal() {
                    continue;
                }
                job.status = JobStatus::Stopping;
                job.kill_reason = Some("app shutdown".to_string());
                job.cancel_flag.store(true, Ordering::SeqCst);
                out.push(job.pgid);
            }
            out
        };
        let n = pgids.len();
        for pgid in pgids.into_iter().flatten() {
            super::super::bash_op::signal_group(pgid, "TERM");
            super::super::bash_op::signal_group(pgid, "KILL");
        }
        n
    }

    pub fn insert_workflow_job(&self, id: &str, label: &str, owner: Option<String>) {
        let mut rec = JobRecord::new(id, label, owner);
        rec.kind = "workflow".to_string();
        self.insert_job(rec);
    }

    pub fn cancel_flag_for(&self, id: &str) -> Arc<AtomicBool> {
        self.cancel_flag(id)
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)))
    }

    pub fn settle_external_status(&self, id: &str, kind: &str, detail: Option<String>) {
        let status = match kind {
            "completed" => JobStatus::Completed,
            "killed" => JobStatus::Killed,
            "failed" => JobStatus::Failed,
            _ => JobStatus::Failed,
        };
        self.settle_external(id, status, detail);
    }
}

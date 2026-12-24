//! Sync-to-async bridge for web tools over one owned multi-thread tokio runtime.

use std::future::Future;
use std::sync::{mpsc, OnceLock};
use std::time::Duration;

type Job = Box<dyn FnOnce(&tokio::runtime::Runtime) + Send>;

fn bridge_sender() -> mpsc::Sender<Job> {
    static BRIDGE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    BRIDGE
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            // bgv-allow(raw-thread-spawn): single long-lived bridge thread owning the multi-thread tokio runtime so sync tool callers (spawn_blocking or test threads) never call block_on on a tokio worker thread.
            std::thread::spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .thread_name("tessari-web-bridge")
                    .build()
                else {
                    return;
                };
                while let Ok(job) = rx.recv() {
                    job(&rt);
                }
                rt.shutdown_timeout(Duration::from_secs(2));
            });
            tx
        })
        .clone()
}

/// Runs an async network future to completion off the caller thread within `budget_ms`.
pub(crate) fn run_web_future<T, F>(
    future: F,
    budget_ms: u64,
    timeout_message: &str,
) -> Result<T, String>
where
    T: Send + 'static,
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel::<Result<T, String>>(1);
    let timeout_message_owned = timeout_message.to_string();
    let job: Job = Box::new(move |rt| {
        let out = rt.block_on(async move {
            match tokio::time::timeout(Duration::from_millis(budget_ms), future).await {
                Ok(inner) => inner,
                Err(_) => Err(timeout_message_owned),
            }
        });
        let _ = tx.send(out);
    });
    bridge_sender()
        .send(job)
        .map_err(|_| "web transport unavailable".to_string())?;
    rx.recv_timeout(Duration::from_millis(budget_ms.saturating_add(1_000)))
        .unwrap_or_else(|_| Err(timeout_message.to_string()))
}

//! Shared tokio runtime and the GPUI-to-tokio bridge.
//!
//! GPUI drives its own executor while engine work (child processes, HTTP
//! streams, timers) needs a tokio runtime. Every engine-touching async
//! operation that starts from the UI goes through [`bridge`]: the work runs
//! on the shared runtime and the result is awaited on the caller's executor.

use std::sync::OnceLock;

/// The process-wide multi-threaded tokio runtime.
///
/// Invariant: built once at first use; a build failure means no reactor at
/// all, which is a fatal startup condition — hence `expect`.
pub fn tokio_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime: multi-thread reactor unavailable at startup")
    })
}

/// Runs `work` on the shared tokio runtime and resolves it on the caller's
/// executor.
///
/// The receiver is dropped only after the worker sent its value (or the
/// runtime went away); both failure shapes map to an error string — never a
/// panic, never an unwrap.
pub async fn bridge<T>(
    work: impl std::future::Future<Output = std::result::Result<T, String>> + Send + 'static,
) -> std::result::Result<T, String>
where
    T: Send + 'static,
{
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let _worker = tokio_runtime().spawn(async move {
        let value = work.await;
        let _ = sender.send(value);
    });
    match receiver.await {
        Ok(result) => result,
        Err(_) => Err("engine runtime bridge closed before the work finished".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_runs_tokio_work_from_a_foreign_executor() {
        // `futures::executor::block_on` is NOT a tokio runtime: if the tokio
        // work (timer, child process) ran on the caller instead of the
        // runtime, awaiting it here would panic with "no reactor running".
        let value = futures::executor::block_on(bridge(async {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            tokio::process::Command::new("/usr/bin/true")
                .output()
                .await
                .map_err(|error| error.to_string())
                .map(|_| ())
        }));
        assert_eq!(value, Ok(()));
    }

    #[test]
    fn bridge_maps_a_dead_worker_to_an_error() {
        // The worker panics before sending: tokio catches it inside the task,
        // the receiver closes, and the bridge reports an error instead of
        // unwrapping.
        let value = futures::executor::block_on(bridge::<()>(async {
            panic!("worker aborted");
        }));
        assert!(value.is_err());
    }
}

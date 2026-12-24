//! Birth-site regression: `JobRegistry::kill` must signal the process group synchronously
//! so a child never survives because a supervisor thread was not scheduled before exit.

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::bash_op::signal_group;
use super::jobs::{JobRecord, JobRegistry};

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        signal_group(self.0.id(), "KILL");
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn registry_kill_signals_process_group_without_supervisor() {
    let child = Command::new("python3")
        .args(["-c", "import signal; signal.pause()"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("spawn pause child");
    let pgid = child.id();
    let mut guard = ChildGuard(child);

    // Yield briefly via bounded deadline so python installs default SIGTERM disposition
    // (exec sets disposition before execve returns; try_wait confirms it is running).
    assert!(guard.0.try_wait().expect("try_wait").is_none());

    let reg = JobRegistry::new();
    let mut rec = JobRecord::new("bash-sync-test", "pause", Some("owner-a".to_string()));
    rec.pgid = Some(pgid);
    reg.insert_job(rec);

    let (already_finished, status, _) = reg
        .kill(
            "bash-sync-test",
            Some("owner-a"),
            Some("test stop".to_string()),
        )
        .expect("kill ok");
    assert!(!already_finished && status == "stopping");

    let deadline = Instant::now() + Duration::from_millis(3_000);
    let mut exited = None;
    while Instant::now() < deadline {
        if let Some(st) = guard.0.try_wait().expect("try_wait after kill") {
            exited = Some(st);
            break;
        }
        std::thread::yield_now();
    }
    assert!(
        exited.is_some(),
        "job_kill returned without delivering SIGTERM to process group {pgid} (child still running without supervisor)"
    );
}

#[test]
fn spawned_job_records_pgid_for_synchronous_kill() {
    let reg = Arc::new(JobRegistry::new());
    let id = super::bash_proc::spawn_job(
        "python3 -c 'import signal; signal.pause()'",
        std::env::temp_dir().as_path(),
        Some("owner-b".to_string()),
        &reg,
    )
    .expect("spawn background job");

    let pgid = reg.pgid_of(&id);
    assert!(
        pgid.is_some_and(|p| p > 0),
        "spawn_job must record child process group id on job record"
    );

    reg.kill(&id, Some("owner-b"), None).expect("kill bg job");
    reg.wait(&id, Some("owner-b"), 5_000.0, "5000")
        .expect("wait bg job");
    assert!(
        reg.is_terminal_now(&id),
        "killed background job must settle within bounded wait"
    );
    if let Some(pgid) = pgid {
        signal_group(pgid, "KILL");
    }
}

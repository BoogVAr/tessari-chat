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

#[test]
fn kill_all_running_for_shutdown_terminates_term_ignoring_groups_across_owners() {
    let reg = JobRegistry::new();
    let mut guard1 = ChildGuard(spawn_term_ignoring_child());
    let mut guard2 = ChildGuard(spawn_term_ignoring_child());
    wait_child_ready(&mut guard1.0);
    wait_child_ready(&mut guard2.0);

    for (idx, child) in [(1, &guard1.0), (2, &guard2.0)] {
        let mut rec = JobRecord::new(
            &format!("bg-shut-{idx}"),
            &format!("pause-{idx}"),
            Some(format!("owner-{idx}")),
        );
        rec.pgid = Some(child.id());
        rec.kind = if idx == 1 {
            "bash".to_string()
        } else {
            "workflow".to_string()
        };
        reg.insert_job(rec);
    }
    // Already-finished job is not counted or touched.
    let mut done_rec = JobRecord::new("bg-done", "done", Some("owner-9".to_string()));
    done_rec.status = super::jobs::JobStatus::Completed;
    reg.insert_job(done_rec);

    let killed = reg.kill_all_running_for_shutdown();
    assert_eq!(killed, 2, "exactly the 2 running jobs marked and signalled");

    for (idx, child) in [(1, &mut guard1.0), (2, &mut guard2.0)] {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if child.try_wait().expect("try_wait").is_some() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "child {idx} still alive after shutdown kill_all"
            );
            let m = std::sync::Mutex::new(());
            let cv = std::sync::Condvar::new();
            if let Ok(g) = m.lock() {
                if let Ok((d, _)) = cv.wait_timeout(g, Duration::from_millis(20)) {
                    drop(d);
                }
            };
        }
    }
    assert!(reg
        .cancel_flag("bg-shut-1")
        .is_some_and(|f| f.load(std::sync::atomic::Ordering::SeqCst)));
    assert!(reg
        .cancel_flag("bg-shut-2")
        .is_some_and(|f| f.load(std::sync::atomic::Ordering::SeqCst)));
}

fn spawn_term_ignoring_child() -> Child {
    Command::new("python3")
        .args(["-c", "import signal; signal.signal(signal.SIGTERM, signal.SIG_IGN); print('READY', flush=True); signal.pause()"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("spawn term-ignoring child")
}

fn wait_child_ready(child: &mut Child) {
    use std::io::{BufRead, BufReader};
    let stdout = child.stdout.take().expect("child stdout piped");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read READY line");
    assert_eq!(
        line.trim(),
        "READY",
        "child installed SIGTERM ignore handler before signal"
    );
}

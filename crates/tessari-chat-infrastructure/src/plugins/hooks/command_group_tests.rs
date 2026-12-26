//! Regression tests for command-hook process-group cleanup on timeout.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use super::model::{HookEvent, HookFailurePolicy};
use super::{run_command_hook, CommandHookEntry};

#[tokio::test]
#[cfg(unix)]
async fn command_hook_timeout_kills_process_group_grandchildren() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("g15-hook-grp-{}-{nonce}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("temp root");

    let pidfile = root.join("grandchild.pid");
    let script_path = root.join("spawn_tail.sh");
    let script = format!(
        "#!/bin/sh\ntail -f /dev/null &\necho $! > {}\nwait\n",
        pidfile.display()
    );
    std::fs::write(&script_path, script).expect("write hook script");

    let entry = CommandHookEntry {
        key: "PreToolUse#g15-group".to_string(),
        event: HookEvent::PreToolUse,
        matcher: None,
        command: "/bin/sh".to_string(),
        args: Some(vec![script_path.to_string_lossy().into_owned()]),
        timeout_secs: 1,
        on_failure: HookFailurePolicy::Continue,
        runnable: true,
    };

    let root_p: PathBuf = root.clone();
    let res = tokio::time::timeout(
        Duration::from_secs(10),
        run_command_hook(&entry, &root_p, &root_p, &root_p, "{}", &BTreeMap::new()),
    )
    .await
    .expect("run_command_hook must return within outer bound");
    assert!(res.timed_out, "expected command hook to time out: {res:?}");

    let pid_text = std::fs::read_to_string(&pidfile).expect("grandchild pid file written");
    let pid: i32 = pid_text.trim().parse().expect("pid is integer");

    let gone = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            // SAFETY: signal 0 performs an existence check only (delivers no signal);
            // pid is a positive integer read from the spawned grandchild pidfile.
            let alive = unsafe { libc::kill(pid, 0) } == 0;
            if !alive {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(
        gone.is_ok(),
        "F-012 regression: hook grandchild pid {pid} must be terminated with hook timeout"
    );

    let _ = std::fs::remove_dir_all(&root);
}

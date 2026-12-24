//! Pure and stdio helpers for the workflow Node NDJSON bridge.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ChildStdin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tessari_chat_infrastructure::tools::validate_tool_args;

pub(crate) fn find_node() -> Option<PathBuf> {
    for fixed in ["/opt/homebrew/bin/node", "/usr/local/bin/node"] {
        let p = PathBuf::from(fixed);
        if p.is_file() {
            return Some(p);
        }
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join("node");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub(crate) fn write_stdin_line(stdin: &Arc<Mutex<ChildStdin>>, v: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(v).map_err(|e| e.to_string())?;
    line.push('\n');
    let mut guard = stdin
        .lock()
        .map_err(|_| "workflow stdin poisoned".to_string())?;
    guard
        .write_all(line.as_bytes())
        .and_then(|()| guard.flush())
        .map_err(|e| e.to_string())
}

pub(crate) async fn run_cancel_watch(flag: &std::sync::atomic::AtomicBool) {
    loop {
        if flag.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let _ = tokio::time::timeout(Duration::from_millis(60), std::future::pending::<()>()).await;
    }
}

pub(crate) fn extract_structured(text: &str, schema: &Value) -> Option<Value> {
    for (idx, ch) in text.char_indices() {
        if ch != '{' {
            continue;
        }
        let mut stream = serde_json::Deserializer::from_str(&text[idx..]).into_iter::<Value>();
        if let Some(Ok(val)) = stream.next() {
            if val.is_object() && validate_tool_args(schema, &val, &[], None).is_ok() {
                return Some(val);
            }
        }
    }
    None
}

pub(crate) fn read_stdout_lines(
    stdout: std::process::ChildStdout,
    tx: tokio::sync::mpsc::Sender<Value>,
) {
    let reader = io::BufReader::new(stdout);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(&line) {
            if tx.blocking_send(val).is_err() {
                break;
            }
        }
    }
}

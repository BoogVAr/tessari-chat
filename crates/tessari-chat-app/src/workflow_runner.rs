//! Real JavaScript workflow runner bridging the verbatim dsh-workflow-ptc guest to Rust child agents.

use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::task::JoinSet;

use tessari_chat_infrastructure::tools::{
    render_workflow_background, render_workflow_result, validate_delegation_args,
    validate_workflow_meta, workflow_stop_reason_error, WORKFLOW_MAX_RESULT_CHARS,
};

use super::child_agent::{
    child_offered_tools, cleanup_child_processes, run_child_agent_turn, ChildContext,
    ChildTurnRequest,
};
use super::workflow_bridge_util::{
    extract_structured, find_node, read_stdout_lines, run_cancel_watch, write_stdin_line,
};

const GUEST_SOURCE: &str = include_str!("../assets/workflow_guest.mjs");
const DRIVER: &str = r###"// tessari-b6-workflow-guest bridge driver
import * as vm from "node:vm";
import * as readline from "node:readline";
import process from "node:process";

const src = process.env.TESSARI_WORKFLOW_GUEST_SRC || "";
delete process.env.TESSARI_WORKFLOW_GUEST_SRC;
const guestUrl = "data:text/javascript;charset=utf-8," + encodeURIComponent(src);
const { runWorkflowGuest } = await import(guestUrl);

const send = (obj) => { process.stdout.write(JSON.stringify(obj) + "\n"); };
let initResolve;
const initPromise = new Promise((res) => { initResolve = res; });
const childSlots = new Map();
let nextCallId = 1;

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", (line) => {
  if (!line.trim()) return;
  let m;
  try { m = JSON.parse(line); } catch { return; }
  if (m.type === "init") {
    initResolve(m.init);
  } else if (m.type === "child_done") {
    const slot = childSlots.get(m.callId);
    if (slot) {
      slot.resolve(m.result);
    }
  }
});

const host = {
  begin: () => initPromise,
  progress: (batch) => {
    send({ type: "progress", events: batch });
    return Promise.resolve();
  },
  startChild: (request) => {
    const callId = nextCallId++;
    let resolve;
    const promise = new Promise((res) => { resolve = res; });
    childSlots.set(callId, { promise, resolve });
    send({ type: "start_child", callId, request });
    return Promise.resolve({ callId, childId: "wf-child-" + callId });
  },
  childResult: ({ callId }) => {
    const slot = childSlots.get(callId);
    if (!slot) return Promise.reject(new Error("unknown workflow callId " + callId));
    slot.promise.catch(() => {});
    return slot.promise;
  },
  disposeChild: ({ callId }) => {
    send({ type: "dispose_child", callId });
    return Promise.resolve();
  }
};

try {
  const init = await initPromise;
  const filename = "workflow:" + String(init.meta && init.meta.name ? init.meta.name : "workflow");
  try {
    new vm.Script("(async () => {\n" + String(init.body) + "\n})()", { filename, lineOffset: -1 });
  } catch (syntaxErr) {
    send({ type: "syntax_error", error: "workflow script does not parse: " + String(syntaxErr) });
    rl.close();
    process.exit(2);
  }
  const result = await runWorkflowGuest(host);
  send({
    type: "final",
    stopReason: result.stopReason,
    error: result.error === undefined ? null : String(result.error),
    agentsStarted: result.agentsStarted,
    renderedJson: JSON.stringify(result.value === undefined ? null : result.value, null, 2)
  });
  rl.close();
  process.exit(0);
} catch (err) {
  send({ type: "fatal", error: String((err && err.stack) || err) });
  rl.close();
  process.exit(1);
}
"###;

struct BridgeResult {
    stop_reason: String,
    error: Option<String>,
    agents_started: i64,
    rendered_json: String,
}

struct NodeGuard(Child);

impl Drop for NodeGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn drive_bridge(
    script: &str,
    meta: Value,
    tool_args: Option<Value>,
    ctx: &ChildContext,
    run_cancel: Arc<AtomicBool>,
) -> Result<BridgeResult, String> {
    let node_bin = find_node()
        .ok_or_else(|| "workflow requires a Node.js runtime on PATH (not found)".to_string())?;
    let parallel = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let max_concurrent = parallel.saturating_sub(2).clamp(1, 16);
    let mut init_map = serde_json::Map::new();
    init_map.insert("meta".to_string(), meta.clone());
    init_map.insert("body".to_string(), Value::String(script.to_string()));
    if let Some(a) = tool_args {
        init_map.insert("args".to_string(), a);
    }
    init_map.insert(
        "limits".to_string(),
        json!({
            "maxConcurrentAgents": max_concurrent,
            "maxTotalAgents": 1000,
            "maxItemsPerCall": 4096,
            "syncTimeoutMs": 5000
        }),
    );

    let mut cmd = Command::new(node_bin);
    cmd.arg("--input-type=module")
        .arg("-e")
        .arg(DRIVER)
        .env("TESSARI_WORKFLOW_GUEST_SRC", GUEST_SOURCE)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut spawned = cmd.spawn().map_err(|e| e.to_string())?;
    let child_stdin = spawned
        .stdin
        .take()
        .ok_or_else(|| "workflow node stdin unavailable".to_string())?;
    let stdout = spawned
        .stdout
        .take()
        .ok_or_else(|| "workflow node stdout unavailable".to_string())?;
    let _guard = NodeGuard(spawned);
    let stdin = Arc::new(Mutex::new(child_stdin));

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(256);
    // bgv-allow(raw-thread-spawn): owned blocking reader for this workflow Node child's stdout NDJSON protocol, exits on pipe EOF.
    std::thread::spawn(move || read_stdout_lines(stdout, tx));

    let mut tasks: JoinSet<()> = JoinSet::new();
    let child_owners: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let inner_result: Result<BridgeResult, String> = async {
        write_stdin_line(
            &stdin,
            &json!({ "type": "init", "init": Value::Object(init_map) }),
        )?;

        loop {
            let msg = tokio::select! {
                biased;
                _ = run_cancel_watch(&run_cancel) => {
                    return Ok(BridgeResult {
                        stop_reason: "cancelled".to_string(),
                        error: Some("parent step aborted".to_string()),
                        agents_started: 0,
                        rendered_json: "null".to_string(),
                    });
                }
                m = rx.recv() => m,
            };
            let Some(msg) = msg else {
                return Ok(BridgeResult {
                    stop_reason: "error".to_string(),
                    error: Some("workflow node process exited before result".to_string()),
                    agents_started: 0,
                    rendered_json: "null".to_string(),
                });
            };
            match msg.get("type").and_then(Value::as_str) {
                Some("start_child") => {
                    let call_id = msg.get("callId").and_then(Value::as_u64).unwrap_or(0);
                    let req = msg.get("request").cloned().unwrap_or(Value::Null);
                    let prompt = req
                        .get("prompt")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let schema = req.get("schema").cloned();
                    let child_cancel = Arc::new(AtomicBool::new(false));
                    let child_owner = format!("{}::wf-{}", ctx.owner, call_id);
                    if let Ok(mut v) = child_owners.lock() {
                        v.push(child_owner.clone());
                    }
                    let child_stdin = Arc::clone(&stdin);
                    let child_ctx = ctx.clone();
                    tasks.spawn(async move {
                        let mut prompt_text = prompt;
                        if let Some(s) = &schema {
                            prompt_text = format!(
                                "{prompt_text}\nRespond with ONLY one valid JSON object matching this JSON Schema (no markdown fences, no commentary): {s}"
                            );
                        }
                        let tools = child_offered_tools(child_ctx.mode);
                        let child_chat = tessari_chat_types::ChatId::new();
                        let convo = tessari_chat_core::chats::ChatMessage::new(
                            tessari_chat_types::MessageId::new(),
                            child_chat,
                            tessari_chat_core::chats::Role::User,
                            prompt_text,
                            std::time::SystemTime::now(),
                        )
                        .map(|m| vec![m])
                        .unwrap_or_default();
                        let system = "You are a child agent executing one workflow step for an orchestration script. Do the task directly and finish with a clear final answer.".to_string();
                        let notify = tokio::sync::Notify::new();
                        let run_res = run_child_agent_turn(
                            &child_ctx,
                            ChildTurnRequest {
                                chat_id: child_chat,
                                convo,
                                system_text: system,
                                tools,
                                cancel: child_cancel,
                                cancel_notify: std::sync::Arc::new(notify),
                                child_owner: child_owner.clone(),
                            },
                        )
                        .await;
                        cleanup_child_processes(&child_owner);
                        let result_payload = match run_res {
                            Ok(out) if !out.cancelled => {
                                let mut rp = json!({
                                    "stopReason": "completed",
                                    "output": [{ "type": "text", "text": out.text }]
                                });
                                if let Some(s) = &schema {
                                    if let Some(st) = extract_structured(&out.text, s) {
                                        rp["structured"] = st;
                                    }
                                }
                                rp
                            }
                            Ok(out) => json!({
                                "stopReason": "aborted",
                                "output": [{ "type": "text", "text": out.text }]
                            }),
                            Err(_) => json!({ "stopReason": "error", "output": [] }),
                        };
                        let _ = write_stdin_line(
                            &child_stdin,
                            &json!({ "type": "child_done", "callId": call_id, "result": result_payload }),
                        );
                    });
                }
                Some("progress") | Some("dispose_child") => {}
                Some("syntax_error") => {
                    let msg = msg
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("workflow script does not parse")
                        .to_string();
                    return Err(msg);
                }
                Some("fatal") => {
                    let detail = msg
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown workflow runtime error")
                        .to_string();
                    return Ok(BridgeResult {
                        stop_reason: "error".to_string(),
                        error: Some(detail),
                        agents_started: 0,
                        rendered_json: "null".to_string(),
                    });
                }
                Some("final") => {
                    let stop_reason = msg
                        .get("stopReason")
                        .and_then(Value::as_str)
                        .unwrap_or("error")
                        .to_string();
                    let error = msg
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let agents_started = msg
                        .get("agentsStarted")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let rendered_json = msg
                        .get("renderedJson")
                        .and_then(Value::as_str)
                        .unwrap_or("null")
                        .to_string();
                    return Ok(BridgeResult {
                        stop_reason,
                        error,
                        agents_started,
                        rendered_json,
                    });
                }
                _ => {}
            }
        }
    }
    .await;

    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    let owners = child_owners.lock().map(|v| v.clone()).unwrap_or_default();
    for owner in owners {
        cleanup_child_processes(&owner);
    }
    inner_result
}

pub(crate) async fn execute_workflow_tool(
    args: &Value,
    ctx: &ChildContext,
) -> Result<String, String> {
    validate_delegation_args("workflow", args)?;
    let meta_raw = args.get("meta").cloned().unwrap_or(Value::Null);
    let meta = validate_workflow_meta(&meta_raw)?;
    let script = args.get("script").and_then(Value::as_str).unwrap_or("");
    tessari_chat_infrastructure::tools::check_workflow_meta_statement(script)?;
    let meta_name = meta
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("workflow")
        .to_string();
    let run_bg = args
        .get("run_in_background")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let tool_args = args.get("args").cloned();

    if run_bg {
        static BG_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = BG_SEQ.fetch_add(1, Ordering::Relaxed);
        let job_id = format!("wfjob-{seq}");
        let jobs = tessari_chat_infrastructure::tools::shared_jobs_arc();
        jobs.insert_workflow_job(&job_id, &meta_name, Some(ctx.owner.clone()));

        let script_c = script.to_string();
        let meta_c = meta.clone();
        let ctx_c = ctx.clone();
        let jid = job_id.clone();
        let jobs_c = jobs.clone();
        let meta_name_bg = meta_name.clone();
        let handle = tokio::spawn(async move {
            let cancel_flag = jobs_c.cancel_flag_for(&jid);
            let run = drive_bridge(&script_c, meta_c, tool_args, &ctx_c, cancel_flag).await;
            match run {
                Ok(br) if br.stop_reason == "completed" => {
                    let rendered = render_workflow_result(
                        &meta_name_bg,
                        br.agents_started,
                        &br.rendered_json,
                        WORKFLOW_MAX_RESULT_CHARS,
                    );
                    jobs_c.push_output(&jid, false, rendered.as_bytes());
                    let noun = if br.agents_started == 1 {
                        "agent"
                    } else {
                        "agents"
                    };
                    jobs_c.settle_external_status(
                        &jid,
                        "completed",
                        Some(format!("{} {noun}", br.agents_started)),
                    );
                }
                Ok(br) if br.stop_reason == "cancelled" => {
                    jobs_c.settle_external_status(&jid, "killed", None);
                }
                Ok(br) => {
                    jobs_c.settle_external_status(
                        &jid,
                        "failed",
                        Some(br.error.unwrap_or_else(|| "unknown error".to_string())),
                    );
                }
                Err(e) => {
                    jobs_c.settle_external_status(&jid, "failed", Some(e));
                }
            }
        });
        tessari_chat_infrastructure::tools::track_bg_task(handle);
        return Ok(render_workflow_background(&meta_name, &job_id));
    }

    let br = drive_bridge(script, meta, tool_args, ctx, ctx.cancel.clone()).await?;
    if let Some(err) = workflow_stop_reason_error(&br.stop_reason, br.error.as_deref()) {
        return Err(err);
    }
    Ok(render_workflow_result(
        &meta_name,
        br.agents_started,
        &br.rendered_json,
        WORKFLOW_MAX_RESULT_CHARS,
    ))
}

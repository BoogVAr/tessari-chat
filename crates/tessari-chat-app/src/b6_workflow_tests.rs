//! B6 real Node VM workflow bridge tests against dsh-workflow-ptc guest source.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::b6_support::{child_ctx, run_rt, FakeEngine, FakeMode};
use crate::workflow_runner::execute_workflow_tool;
use tessari_chat_infrastructure::tools::execute_tool_with_owner;

static WORKFLOW_TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn workflow_serial_guard() -> (
    std::sync::MutexGuard<'static, ()>,
    tokio::sync::MutexGuard<'static, ()>,
) {
    let workflow_guard = WORKFLOW_TEST_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let global_guard =
        futures::executor::block_on(crate::b6_support::global_shutdown_test_serial().lock());
    (workflow_guard, global_guard)
}

async fn job_call(name: &'static str, v: Value) -> Result<String, String> {
    let args = v.to_string();
    tokio::task::spawn_blocking(move || {
        execute_tool_with_owner(name, &args, None, &[], Some("wf-owner-3"))
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
}

async fn pause_brief() {
    let _ = tokio::time::timeout(Duration::from_millis(20), std::future::pending::<()>()).await;
}
fn wf_args(script: &str, name: &str, args: Option<Value>) -> Value {
    let mut v = json!({
        "script": script,
        "meta": { "name": name, "description": "test workflow" }
    });
    if let Some(a) = args {
        v["args"] = a;
    }
    v
}

fn stray_workflow_nodes() -> usize {
    let out = std::process::Command::new("/bin/ps")
        .args(["-Ao", "args"])
        .output()
        .expect("run ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("node") && l.contains("tessari-b6-workflow-guest"))
        .count()
}

#[test]
fn workflow_pure_script_runs_real_node_vm_and_combinators() {
    let _serial = workflow_serial_guard();
    run_rt(async {
        tokio::time::timeout(Duration::from_secs(20), async {
            let fake = FakeEngine::new(FakeMode::Scripted, vec![]);
            let ctx = child_ctx(fake, "wf-owner-1", tessari_chat_ui::ComposerMode::Auto);
            let args = wf_args(
                "const vals = await pipeline([1, 2, 3], (v) => v * 3); return { vals, total: vals.reduce((a, b) => a + b, 0), tag: args.tag };",
                "pure-math",
                Some(json!({"tag": "ok"})),
            );
            let out = execute_workflow_tool(&args, &ctx).await.expect("pure workflow ok");
            assert!(
                out.starts_with("workflow \"pure-math\" completed (0 agents).\nReturn value:\n{"),
                "renderResult prefix exact: {out}"
            );
            assert!(out.contains("\"total\": 18") && out.contains("\"tag\": \"ok\""), "{out}");

            let parallel_args = wf_args(
                "const r = await parallel([() => 'a', () => { throw new Error('boom'); }]); return { r };",
                "par-fail",
                None,
            );
            let out2 = execute_workflow_tool(&parallel_args, &ctx).await.expect("parallel workflow ok");
            assert!(out2.contains("\"r\": [") && out2.contains("\"a\"") && out2.contains("null"), "non-fatal thunk null: {out2}");
        })
        .await
        .expect("workflow scenario timeout");
    });
    for _ in 0..50 {
        if stray_workflow_nodes() == 0 {
            break;
        }
        crate::b6_support::wait_brief(20);
    }
    assert_eq!(
        stray_workflow_nodes(),
        0,
        "0 workflow node processes after foreground runs"
    );
}

#[test]
fn workflow_agent_bridge_calls_rust_child_and_structured_schema() {
    let _serial = workflow_serial_guard();
    run_rt(async {
        tokio::time::timeout(Duration::from_secs(25), async {
            let fake = FakeEngine::new(
                FakeMode::Scripted,
                vec![
                    "BRIDGE_CHILD_REPLY",
                    "prefix {\"ok\": true, \"n\": 5} suffix",
                ],
            );
            let ctx = child_ctx(
                fake.clone(),
                "wf-owner-2",
                tessari_chat_ui::ComposerMode::Auto,
            );

            let plain = wf_args(
                "const r = await agent('say hi'); return { echoed: r };",
                "sub-flow",
                None,
            );
            let out = execute_workflow_tool(&plain, &ctx)
                .await
                .expect("agent workflow ok");
            assert!(
                out.starts_with("workflow \"sub-flow\" completed (1 agent).\nReturn value:\n"),
                "{out}"
            );
            assert!(
                out.contains("BRIDGE_CHILD_REPLY"),
                "child text bridged into guest: {out}"
            );

            let schema = json!({
                "type": "object",
                "properties": { "ok": { "type": "boolean" }, "n": { "type": "integer" } },
                "required": ["ok", "n"]
            });
            let st_args = wf_args(
                &format!(
                    "const v = await agent('json', {{ schema: {} }}); return {{ v }};",
                    schema
                ),
                "structured-flow",
                None,
            );
            let out2 = execute_workflow_tool(&st_args, &ctx)
                .await
                .expect("structured workflow ok");
            assert!(
                out2.contains("\"ok\": true") && out2.contains("\"n\": 5"),
                "validated structured result: {out2}"
            );
        })
        .await
        .expect("bridge scenario timeout");
    });
}

#[test]
fn workflow_exact_refusals_and_background_job_and_cancel_orphan_free() {
    let _serial = workflow_serial_guard();
    run_rt(async {
        tokio::time::timeout(Duration::from_secs(30), async {
            let fake = FakeEngine::new(FakeMode::Hang, vec![]);
            let ctx = child_ctx(fake.clone(), "wf-owner-3", tessari_chat_ui::ComposerMode::Auto);

            let bad_meta = json!({"script": "return 1", "meta": {"name": "x", "description": ""}});
            assert_eq!(
                execute_workflow_tool(&bad_meta, &ctx).await,
                Err("invalid meta: meta.description must be a non-empty string".to_string())
            );
            let header_body = wf_args("export const meta = { name: 'x' };", "m", None);
            assert_eq!(
                execute_workflow_tool(&header_body, &ctx).await,
                Err("workflow meta rides the `meta` request field, not the script: remove the `export const meta = {...}` statement from the body".to_string())
            );

            let effort_script = wf_args("await agent('p', { effort: 'high' }); return 1;", "bad-opt", None);
            let err = execute_workflow_tool(&effort_script, &ctx).await.expect_err("unsupported effort refused");
            assert!(err.starts_with("workflow run failed: "), "stopReasonError prefix: {err}");
            assert!(err.contains("agent() option \"effort\" is deferred"), "guest option message: {err}");

            let bg_args = json!({
                "script": "return { done: 42 };",
                "meta": { "name": "bg-flow", "description": "bg test" },
                "run_in_background": true
            });
            let bg_ack = execute_workflow_tool(&bg_args, &ctx).await.expect("bg workflow started");
            assert!(
                bg_ack.starts_with("workflow \"bg-flow\" started in the background as job ")
                    && bg_ack.ends_with(". Its return value arrives with the completion notice; check on it with job_output, stop it with job_kill."),
                "background render exact: {bg_ack}"
            );
            let marker = "started in the background as job ";
            let mpos = bg_ack.find(marker).expect("marker") + marker.len();
            let job_id = bg_ack[mpos..]
                .split(". Its return")
                .next()
                .expect("job id")
                .to_string();
            let mut got_value = false;
            for _ in 0..100 {
                let out = job_call(
                    "job_output",
                    json!({"job_id": job_id, "wait": true, "timeout_ms": 200}),
                )
                .await
                .expect("job_output ok");
                if out.contains("\"done\": 42") {
                    got_value = true;
                    break;
                }
                pause_brief().await;
            }
            assert!(got_value, "background workflow job_output carries rendered result");

            let hang_bg = json!({
                "script": "await agent('hang'); return 1;",
                "meta": { "name": "bg-hang", "description": "hang" },
                "run_in_background": true
            });
            let h_ack = execute_workflow_tool(&hang_bg, &ctx).await.expect("hang bg started");
            let hpos = h_ack.find(marker).expect("marker") + marker.len();
            let h_job = h_ack[hpos..].split(". Its return").next().expect("job id").to_string();
            // Wait until at least one child engine call started so cancel hits live child
            let deadline = Instant::now() + Duration::from_secs(5);
            while fake.calls.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
                pause_brief().await;
            }
            assert!(fake.calls.load(Ordering::SeqCst) > 0, "background child engine call started");
            let killed = job_call("job_kill", json!({"job_id": h_job}))
                .await
                .expect("job_kill ok");
            assert_eq!(killed, format!("requested cancellation of job {h_job}"));
            for _ in 0..200 {
                let out = job_call("job_output", json!({"job_id": h_job})).await.unwrap_or_default();
                if out.contains("killed") {
                    break;
                }
                pause_brief().await;
            }
            let final_out = job_call("job_output", json!({"job_id": h_job})).await.unwrap_or_default();
            assert!(final_out.contains("killed"), "cancelled workflow job status killed: {final_out}");
        })
        .await
        .expect("refusal/bg scenario timeout");
    });

    for _ in 0..50 {
        if stray_workflow_nodes() == 0 {
            break;
        }
        crate::b6_support::wait_brief(20);
    }
    assert_eq!(
        stray_workflow_nodes(),
        0,
        "no orphan Node workflow process left after cancellation"
    );
}

#[test]
fn workflow_foreground_cancel_and_syntax_error_exact() {
    let _serial = workflow_serial_guard();
    run_rt(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let fake = FakeEngine::new(FakeMode::Scripted, vec![]);
            let ctx = child_ctx(fake, "wf-owner-cancel", tessari_chat_ui::ComposerMode::Auto);
            let ok_script = wf_args("return 42;", "cancelled-now", None);
            ctx.cancel.store(true, Ordering::Relaxed);
            let cancelled = execute_workflow_tool(&ok_script, &ctx).await;
            assert_eq!(
                cancelled,
                Err("workflow run was cancelled (parent step aborted)".to_string()),
                "cancelled stopReasonError exact string"
            );

            ctx.cancel.store(false, Ordering::Relaxed);
            let bad_syntax = wf_args("const x = (", "syntax-bad", None);
            let syn_err = execute_workflow_tool(&bad_syntax, &ctx)
                .await
                .expect_err("syntax error refused");
            assert!(
                syn_err.starts_with("workflow script does not parse: "),
                "exact syntax error prefix: {syn_err}"
            );
        })
        .await
        .expect("cancel/syntax scenario timeout");
    });
    for _ in 0..50 {
        if stray_workflow_nodes() == 0 {
            break;
        }
        crate::b6_support::wait_brief(20);
    }
    assert_eq!(
        stray_workflow_nodes(),
        0,
        "no orphan Node process after cancel/syntax runs"
    );
}

//! Local Python stdio MCP fixture script (ASCII only; written to temp dir at test time).
//!
//! No network access and no package installs. Uses blocking stdio + `select` for
//! hanging/late-reply simulation and writes structured events to a log file.

pub(super) const FIXTURE_PY: &str = r#"import json
import os
import select
import subprocess
import sys
import threading

MODE = sys.argv[1]
LOG_PATH = sys.argv[2] if len(sys.argv) > 2 else ""

log_lock = threading.Lock()


def log_event(obj):
    if not LOG_PATH:
        return
    line = json.dumps(obj) + "\n"
    with log_lock:
        with open(LOG_PATH, "a", encoding="utf-8") as f:
            f.write(line)
            f.flush()


def send(obj):
    raw = json.dumps(obj, ensure_ascii=True).encode("utf-8") + b"\n"
    sys.stdout.buffer.write(raw)
    sys.stdout.buffer.flush()


def send_err(req_id, code, message, data=None):
    err = {"code": code, "message": message}
    if data is not None:
        err["data"] = data
    send({"jsonrpc": "2.0", "id": req_id, "error": err})


log_event({"event": "start", "pid": os.getpid(), "has_openai_env": ("OPENAI_API_KEY" in os.environ)})

TOOLS = [
    {"name": "tool_one", "description": "First tool", "inputSchema": {"type": "object", "properties": {"v": {"type": "string"}}}},
    {"name": "tool_two", "description": "Second tool", "inputSchema": {"type": "object", "properties": {}}},
    {"name": "tool_three", "description": "Third tool", "inputSchema": {"type": "object", "properties": {}}},
]


def list_tools_result(params):
    cur = (params or {}).get("cursor")
    if cur == "p2":
        return {"tools": TOOLS[1:], }
    return {"tools": TOOLS[:1], "nextCursor": "p2"}


def call_tool_result(name, arguments):
    if name == "echo":
        val = str((arguments or {}).get("v", ""))
        return {"content": [{"type": "text", "text": "hello-" + val}, {"type": "image", "data": "AAAA"}]}
    if name == "bad":
        return {"content": [{"type": "text", "text": "bad input detail"}], "isError": True}
    if name == "mrtr":
        return {"resultType": "input_required", "inputRequests": {"q1": {"type": "elicit"}}}
    if name == "mrtr_state":
        return {"resultType": "input_required", "requestState": "opaque-state"}
    if name == "env_info":
        info = {
            "has_openai": ("OPENAI_API_KEY" in os.environ),
            "my_conf": os.environ.get("MY_CONF"),
            "has_path": ("PATH" in os.environ),
        }
        return {"content": [{"type": "text", "text": json.dumps(info, sort_keys=True)}]}
    return {"content": [{"type": "text", "text": "unknown-tool"}]}


def handle_msg(msg, state):
    method = msg.get("method")
    req_id = msg.get("id")
    params = msg.get("params") or {}

    if method == "notifications/cancelled":
        cid = params.get("requestId")
        log_event({"event": "cancel", "requestId": cid})
        return

    if method == "notifications/initialized":
        state["initialized"] = True
        log_event({"event": "initialized"})
        return

    if req_id is None:
        return

    if method == "server/discover":
        log_event({"event": "discover"})
        if MODE == "exit_on_discover":
            log_event({"event": "probe_exit", "pid": os.getpid()})
            sys.stdout.buffer.flush()
            sys.stderr.buffer.flush()
            os._exit(1)
        if MODE == "slow_discover":
            log_event({"event": "slow_probe_ignored"})
            return
        if MODE == "legacy_32601":
            send_err(req_id, -32601, "Method not found")
            return
        if MODE == "legacy_32602":
            send_err(req_id, -32602, "Invalid params: no server/discover here")
            return
        if MODE == "modern_32022_only_other":
            send_err(req_id, -32022, "Unsupported protocol version", {"supported": ["2099-01-01"]})
            return
        if MODE == "modern_32022_retry":
            pv = params.get("_meta", {}).get("io.modelcontextprotocol/protocolVersion")
            if pv != "2025-06-18":
                send_err(req_id, -32022, "Unsupported protocol version", {"supported": ["2025-06-18"]})
                return
        # modern_32022_retry second time or modern mode falls here
        send({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"supportedVersions": ["2025-06-18", "2026-07-28"], "capabilities": {"tools": {}}, "instructions": "fixture-modern"},
        })
        return

    if method == "initialize":
        state["init_count"] = state.get("init_count", 0) + 1
        log_event({"event": "initialize", "count": state["init_count"]})
        pv = params.get("protocolVersion", "2025-11-25")
        # Fixture supports 2025-11-25 (and echoes 2025-06-18 if client requested it).
        resp_pv = "2025-11-25" if pv == "2025-11-25" else pv
        send({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": resp_pv,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fixture", "version": "1.0"},
            },
        })
        return

    # Non-initialize request arriving before notifications/initialized in legacy fixture:
    if MODE not in ("modern", "modern_32022_retry"):
        if not state.get("initialized"):
            send_err(req_id, -32001, "Server received request before notifications/initialized")
            return

    if method == "tools/list":
        log_event({"event": "tools_list", "meta_pv": params.get("_meta", {}).get("io.modelcontextprotocol/protocolVersion")})
        if MODE in ("modern", "modern_32022_retry"):
            meta = params.get("_meta") or {}
            if not meta.get("io.modelcontextprotocol/protocolVersion") or "io.modelcontextprotocol/clientCapabilities" not in meta:
                send_err(req_id, -32602, "Missing required _meta protocol fields")
                return
        if MODE == "page_cap":
            # Always returns nextCursor to test page cap of 20 pages.
            send({"jsonrpc": "2.0", "id": req_id, "result": {"tools": [TOOLS[0]], "nextCursor": "again-" + str(req_id)}})
            return
        res = list_tools_result(params)
        if MODE == "modern" and not params.get("cursor"):
            # modern fixture lists all 3 tools in one response when cursor absent
            res = {"tools": TOOLS, "nextCursor": None}
        send({"jsonrpc": "2.0", "id": req_id, "result": res})
        return

    if method == "ping":
        send({"jsonrpc": "2.0", "id": req_id, "result": {}})
        return

    if method == "tools/call":
        name = params.get("name", "")
        log_event({"event": "tools_call", "id": req_id, "name": name, "arguments": params.get("arguments"), "meta_present": "_meta" in params})
        if name == "hang":
            # Never replies to tools/call hang; stays alive reading stdin for cancel.
            log_event({"event": "hang_started"})
            return
        if name == "second_wait":
            def later2():
                select.select([], [], [], 0.3)
                send({"jsonrpc": "2.0", "id": req_id, "result": {"content": [{"type": "text", "text": "SECOND-CORRECT"}]}})
            threading.Thread(target=later2, daemon=True).start()
            return
        if name == "late_reply":
            def later():
                select.select([], [], [], 0.12)
                log_event({"event": "sent_late_reply", "id": req_id})
                send({"jsonrpc": "2.0", "id": req_id, "result": {"content": [{"type": "text", "text": "LATE-RESULT-OLD-ID"}]}})
            threading.Thread(target=later, daemon=True).start()
            return
        send({"jsonrpc": "2.0", "id": req_id, "result": call_tool_result(name, params.get("arguments"))})
        return


def main():
    # Optional noisy stderr before reading anything (diagnostics must not fail connect).
    if MODE == "stderr_noisy":
        secret_val = os.environ.get("MY_CONF", "")
        sys.stderr.write("DIAGNOSTIC_SECRET=" + secret_val + "\n")
        for _ in range(40):
            sys.stderr.write("x" * 120 + "\n")
        sys.stderr.write("STDERR_TAIL_MARKER_END\n")
        sys.stderr.flush()

    # Optional grandchild process for orphan-kill proof (no network, blocks on select).
    grandchild_pid = None
    if MODE == "orphan_tree":
        gc_code = "import os,sys,select; f=open(sys.argv[1],'a'); f.write('GC_PID=' + str(os.getpid()) + chr(10)); f.close(); select.select([],[],[],60)"
        p = subprocess.Popen([sys.executable, "-u", "-c", gc_code, LOG_PATH])
        grandchild_pid = p.pid
        log_event({"event": "grandchild_spawned", "gc_pid": grandchild_pid})

    state = {"initialized": (MODE == "modern" or MODE == "modern_32022_retry")}
    stdin = sys.stdin.buffer
    buf = b""
    while True:
        chunk = stdin.read1(65536)
        if not chunk:
            break
        buf += chunk
        while b"\n" in buf:
            line, buf = buf.split(b"\n", 1)
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line.decode("utf-8"))
            except Exception:
                send_err(None, -32700, "Parse error")
                continue
            handle_msg(msg, state)

    if MODE == "stubborn_close":
        import signal
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        log_event({"event": "stubborn_ignoring_eof"})
        select.select([], [], [], 30)
    # If parent closes stdin cleanly, exit without lingering; orphaned grandchild
    # intentionally does NOT watch stdin so only process-group kill removes it.
    log_event({"event": "stdin_eof"})


if __name__ == "__main__":
    main()
"#;

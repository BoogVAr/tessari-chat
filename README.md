<p align="center">
  <img src="docs/brand/logo.svg" width="96" alt="tessari-chat logo">
</p>

<h1 align="center">tessari-chat</h1>

<p align="center">Native macOS desktop app for chatting with local LLMs and running agent tools in your working folder.<br>
Built in Rust with GPUI. Version 0.0.1 · Apache-2.0 · repository: <code>git@github.com:tessari-ai/tessari-chat.git</code> (development branch <code>dev</code>).</p>

## What works today

Everything below is implemented on branch `dev` and covered by the Rust workspace test suite. Planned or partially built items are listed separately under [Roadmap](#roadmap) so this README does not promise unfinished features.

### Engines and loading models

- **OpenAI-compatible HTTP adapter** for local or remote `/v1/chat/completions` servers, including prior-turn `reasoning_content` replay on the wire.
- **llama.cpp** sidecars (`llama-server`) and manifest-based binary installs for `llama.cpp`, `turboquant` and `prism` (PrismML llama.cpp fork for Bonsai GGUF).
- **MLX** sidecars via managed `mlx_lm.server` processes.
- **Strata** native models via Strata run-configs (`strata://...`) and `serve/server.py`, plus Strata status detection and model installation through Strata's official CLI.
- **Ollama** detection/status and server start on the Engines page, and OpenAI-compatible connections to local endpoints.
- Per-model launch settings (including context size presets and custom context values) persist and do not silently reset to 16k when reselecting a model.

### Model Search and Library

Both Model Search and Library (downloaded models) have the three tabs **`All`**, **`Tessari.AI`** and **`Strata`**.

- **`All`** — Hugging Face search and download options (pick a concrete GGUF/MLX file with size shown in `B`/`KB`/`MB`/`GB`). Library `All` keeps the Downloaded and Found-on-this-computer sections.
- **`Tessari.AI`** — filters Hugging Face by `author=tessari-ai`. While that account has no public models, it shows an honest empty card linking to <https://huggingface.co/tessari-ai> (our own models arrive after our own engine is built). Downloads go to `models/tessari.ai/<model>`.
- **`Strata`** — official Strata catalog grouped into **model family cards** (currently 10 families covering the official variants) instead of a flat list. Clicking a family expands it **in place** to pick a concrete size/quantization variant (with full download size, RAM requirement and fit on this PC) and download **only that chosen variant** via the official Strata installer (`strata install ... --yes --no-start`, never auto-starting a server) into `models/strata/<model>`.
- Downloaded sizes use real on-disk bytes (`disk_bytes` or deduplicated config file sizes), never `0.0 GB` placeholders.

### Chat, tools and modes

- **Working folder discipline:** every chat has a working folder shown as a full path in the composer bar (persisted per chat). File writes and shell commands run inside that folder.
- **Faithful dsh-compatible tool contracts** (`@deepseek-ai/dsh-*` parameter names, ordering, descriptions, prompt sections and refusals). Currently offered: 35 dsh tools (`read`, `write`, `edit`, `glob`, `grep`, `bash`, `job_output`, `job_list`, `job_kill`, `skill`, `todo_write`, `get_goal`, `create_goal`, `update_goal`, `working_directory`, `present`, `read_image`, `web_fetch`, `web_search`, `ask_user_question`, `str_replace_editor`, `terminal_open`, `terminal_send`, `terminal_read`, `terminal_signal`, `terminal_close`, `terminal_list`, `load_workspace_dependencies`, `subagent`, `subagent_fork`, `list_agents`, `send_message`, `interrupt_agent`, `list_subagent_models`, `workflow`) plus our extra **`read_skill_ref`** tool for reading skill reference files (**36 schemas total**). Argument validation follows the dsh schema validator (including exact `oneOf` branch-match refusals) before domain checks. Unit/integration contract parity is verified for all 35 dsh tools; live model-driven E2E against running model servers (`G2`) remains pending under Roadmap.
- **Shell and background jobs** (`dsh-bash-local` / `dsh-jobs-local` defaults):
  - `bash` requires `description` and `command`, runs `/bin/bash -c` in its own process group, defaults to 120 s timeout (cap 600 s), and moves a foreground command to a background job on timeout (`promoteOnTimeout`) instead of killing it.
  - `run_in_background: true` returns a job id immediately; `job_output` consumes output since the previous read (`wait: true` blocks on a condition variable up to `timeout_ms`), `job_list` lists your session's jobs and `job_kill` terminates a job's process group (SIGTERM then SIGKILL).
  - Long output keeps the UTF-8-safe 64 KB tail per stream and writes the full output to a spill file whose path is reported. Jobs are scoped to their chat session (`job <id> belongs to another session` on cross-session access), with at most 10 active jobs per owner.
- **Session goals** (`get_goal`, `create_goal`, `update_goal`, dsh `tool:goal` guidance):
  - State is held per chat session in process memory (goals reset when the app process restarts). `create_goal` defaults to `max_goal_rounds` 256.
  - `edit`/`pause`/`resume`/`create_goal` require a direct human turn; a model round cannot resume a paused goal (`the model cannot resume a paused goal; the user must resume it`). `blocked` from an automatic goal round requires at least 3 goal rounds.
  - In `Ask first` / `Auto` modes an active armed goal continues in bounded automatic `<goal_round>` turns capped by its round budget and the chat loop's 64-round safety ceiling; Stop is honored. Goal-round `complete`/`blocked` inject the dsh closing-message prompt before the reply ends.
- **Working directory and deliverables**:
  - `working_directory` reads the chat working folder or `cd`s into an existing directory inside it, persisting the new folder for subsequent turns.
  - `present` declares 1-8 existing regular files (`Cannot present <path>: not a regular file` for symlinks/directories; runtime default cap is 8 per dsh config even though the parameter description says "at most 4").
- **Images** (`read_image`): accepts PNG/JPEG/WebP/GIF by extension and file signature (20 MiB byte cap, 8192 px side / 64 MP pixel caps, confined to readable roots). It only runs when the model route supports image input — for Strata this requires a non-empty `vision` section in its run config and `ui_vision_enabled` not `false` (`server.py` `vision_policy` rule); other engines default to `false`. Image bytes are sent on the wire as a `role: "tool"` `content` array (`text` envelope + base64 `image_url`), while only the text envelope is stored in chat history. Exercised by unit and wire-serialization tests; a live turn against a real vision model is still pending under Roadmap live E2E.

- **`ask_user_question`** (dsh `tool-ask-user` **legacy** mode — the mode Strata's `preset.mjs` configures):
  - Exact legacy schema: `questions` array of items requiring string `id` and `question`, with optional `header`, `options` (`label` required, `description` optional) and `multi_select` (default `false`); item and option objects set `additionalProperties: true` and there is no `timeout` parameter (Strata default). Output renders as compact JSON `{"answers":[{"id":...,"selected":[...],"custom"?}]}`.
  - Domain and abort contracts from `dsh-user-questions`: empty batch refuses with `ask_user_question requires at least one question`, a non-stream call without an interactive bridge refuses with `no user-questions answerer accepted the request`, and Stop/turn cancellation returns `error: ask_user_question was aborted before the user answered`. (The timed-mode `validateQuestionIds` and `pending` timeout result do not apply in Strata's legacy mode.)
  - Inline card above the composer (`Question for you`): option rows with `[x]`/`[ ]` non-color markers (`multi_select` toggles labels, single-select replaces), an inline custom-answer input per question, `Submit answers` and `Skip`. `Submit answers` validates like Strata's `buildAnswer` (`Answer every question, or skip them.` / `Choose one answer for each question.` shown inline while the card stays open); `Skip` submits one `selected: []` item per question.
  - Classified read-only per Strata `strata-gate.mjs` `READ_ONLY_TOOLS` and `TOOL_GROUPS` `questions` `asks: false`: offered in `Read only` as well as `Ask first`/`Auto` without a separate tool approval card (the question card is the interaction). Covered by exact-schema unit tests against node-extracted contract, pure state tests, 2 headless GPUI window tests on `RootView`, 3 async store-bridge tests (answer round-trip, cancel aborts and clears slot, dropped sender aborts) and 8 RED-proven injections; model-driven live conversation E2E is tracked under Roadmap live E2E.

- **Web** (`web_fetch`, `web_search` — `TOOL_GROUPS` `asks: true`, so both need approval in `Ask first`, run in `Auto` and are excluded from `Read only`):
  - `web_fetch` fetches an HTTP(S) URL and returns markdown (`text/html`, XHTML) or plain text headed by `Fetched <url> (HTTP <status>)` and an explicit untrusted-data notice. Guards match `dsh-web-fetch-http`: URL length <=2048, no `user:pass@` credentials, http/https only, public unicast IP resolution for all answers with pinned DNS addresses per hop, manual redirects only within the same origin up to 5 hops (cross-origin redirects refused with an instruction to retry that URL directly), byte cap 5,000,000 (`Content-Length` over cap refused), body char cap 100,000, final output cap 200,000 chars, and HTML conversion that strips scripts/styles/hidden elements and skips conversion above 512 nesting depth. Unit-tested against loopback `TcpListener` servers only; live external web/model E2E is under Roadmap.
  - `web_search` takes 1-4 non-blank `queries` (up to 8 sources combined, merged round-robin deduplicated by URL) and formats results like dsh `formatSearchOutput` with the untrusted-data notice and a cite-sources instruction. The search backend mirrors Strata's keyless `strata-duckduckgo` provider (DuckDuckGo HTML then lite page, Bing fallback on refusal/failure, per-source cooldown with `Retry-After` respect, polite pacing, 30-minute bounded cache, and exact `BLOCKED_MESSAGE` / `UNREACHABLE_MESSAGE` errors that tell the model not to retry immediately). Exercised against local mock HTTP endpoints only; no external network in unit tests.
- **`str_replace_editor`** (standalone `@deepseek-ai/dsh-tool-str-replace-editor` contract, 36-schema surface):
  - Exact node-verified schema and description (`command` and `path` required; nullable `oneOf` optional `file_text`, `insert_line`, `new_str`, `old_str`, `view_range`) with dsh validator messages (`invalid arguments: "file_text" must match exactly one oneOf branch (matched 0)`) before domain checks. Paths must be non-empty absolute paths and are confined to the chat working directory (`path escapes the working directory` outside it).
  - `view` shows a file as `cat -n` line-numbered text (6-wide right-aligned line number + 2 spaces) with optional `view_range=[start, -1]` and exact `view_range` refusals, or lists a directory up to 2 levels deep (`d\t`/`f\t`/`?\t` rows sorted by path after tab) excluding dot-names, `node_modules` and `__pycache__`. File output over `maxOutputChars` (default 16,000 UTF-16 code units, surrogate-safe) appends dsh `<response clipped><NOTE>...` marker.
  - `create` refuses existing paths (`File already exists at: <path>...`), `str_replace` refuses `new_str: null`, empty/missing `old_str`, non-verbatim and non-unique matches (with exact 1-based line numbers) while an omitted `new_str` deletes the match; `insert` validates `insert_line` in `0..=line_count` and `new_str` presence. Exact success strings verified byte-for-byte in tests. Classified mutating (`is_read_only = false`, excluded in `Read only`).
- **Persistent terminals** (`terminal_open`, `terminal_send`, `terminal_read`, `terminal_signal`, `terminal_close`, `terminal_list` from `@deepseek-ai/dsh-tool-terminal`):
  - Sessions `pty-<n>` are isolated per chat owner (cross-owner access refuses `PTY session <id> belongs to another agent`; duplicate local names per owner refused). Shell `/bin/bash --noprofile --norc -i` runs on a real POSIX PTY (`posix_openpt`, `setsid`, `TIOCSCTTY`, window size 40x160, close-on-exec master/slave descriptors) with no new crate dependencies. System prompt adds dsh `tool:pty` section verbatim (13 `DSH_TOOL_SECTIONS`).
  - Exact dsh render formats and caps: `started terminal session ...`, terminal viewport plus `\n[wait: <reason>]\n[session: ...]`, page read `\n[lines: a-b of N]` (newest-relative `offset` default 0, `count` default 500, dsh `lineBegin = offset` rule and exact offset/count errors), `delivered <sig> to foreground process group <pgid>`, close and list strings, `\n[output truncated]` UTF-8-safe cuts and 256 KiB result cap (`maxResultBytes`). Scrollback ring bounded to 4 MiB / 10,000 lines.
  - `terminal_signal` signals the real foreground process group (`tcgetpgrp`) and refuses shell-targeted SIGKILL (`refusing to SIGKILL the terminal shell; terminate the terminal session instead`). `terminal_close` tears down shell and foreground process groups (SIGTERM then SIGKILL) and reaps the child; closing the master fd on process exit also delivers kernel SIGHUP to the shell (verified in a child-process exit test and `ps` checks, 0 orphans; 10 repeated runs under CPU load).
  - `terminal_send` foreground waits via condition variable (not UI thread, inside `spawn_blocking`) for prompt return (`stdin_read`), foreground stdin wait, `inferred_idle` (3 s, or 3.5 s prompt grace), 30 s `timeout` or `session_exit`; only one send at a time per session (`PTY session <id> already has an active send`). Honest fidelity limit: dsh's OSC-133 shell-integration protocol is not emulated, so prompt return uses trailing `$ `/`# ` prompt + foreground pgid check and non-shell input-wait uses a 300 ms quiet heuristic instead of a kernel stdin-queue depth probe. `run_in_background: true` starts a real `pty-send` job in the shared job registry (`started background job <jobId>`), streaming output into `job_output` and supporting `job_kill` (delivers SIGINT to foreground pgid, settles job `killed`).
  - Read-only split: `terminal_read` and `terminal_list` are read-only; `terminal_open`, `terminal_send`, `terminal_signal` and `terminal_close` are mutating and excluded in `Read only`. Covered by exact-schema tests, pure render/page tests, 6 live PTY integration tests plus the process-exit cleanup test, and RED-proven fault injections. Model-driven live tool calls on a real engine are tracked under Roadmap live E2E.
- **`load_workspace_dependencies`** (dsh `tool-workspace-dependencies` schema, `is_read_only = true`):
  - Exact `parameters: {"type":"object","properties":{}}` schema and verbatim dsh description (the description text comes from dsh and lists an example Office package set). Because neither Strata.app nor `strata-src` contains a dsh `runtime.json` payload manifest, this implementation maps to the **real existing Python environment on this machine** rather than fabricating versions: Strata control Python (`/Applications/Strata.app/Contents/Resources/control/python/bin/python3` when present, else `/usr/bin/python3`), its real `site-packages` directory (sibling `lib/pythonX.Y/site-packages` or `sysconfig` query), and `pythonDistributions` read from real `*.dist-info/METADATA` `Name`/`Version` headers (on this host includes `numpy`). Output is 2-space pretty JSON in dsh key order (`python`, `pythonPackages`, `pythonDistributions`); optional `node`/`pnpm`/`nodePackages` keys are omitted when not part of that Python environment. Every returned path is verified to exist on disk.

- **Async subagents** (`subagent`, `subagent_fork` from `@deepseek-ai/dsh-tool-subagent`):
  - Exact node-dumped schemas, descriptions and the `tool:subagent` prompt section (plus `tool:workflow` section -> 13 `DSH_TOOL_SECTIONS` total). `subagent` exposes `provider`, `model` and `reasoning_effort` matching Strata's `modelSelectionSettings: true` mount; `subagent_fork` does not. Both return `started subagent <id>` immediately and run their model turns asynchronously on the already loaded chat `Engine` (no second model server is started). Child transcripts live in memory per subagent and are not written to the chat database.
  - `subagent_fork` seeds its transcript with the parent's completed turns before the current user turn (`completed_turn_prefix`); `subagent` starts fresh with its system instructions and prompt. Depth is capped at 1: child agents never receive any delegation tool (`subagent`, `subagent_fork`, `workflow`, `send_message`, `interrupt_agent`, `list_agents`, `list_subagent_models`), `ask_user_question` or goal-mutation tools, and are told not to spawn other subagents. At most 4 active children per chat owner; exceeding that refuses with the exact dsh message `subagent limit reached (active child limit: 4); ...`.
  - Child LLM fields are checked in source order (`child LLM `<field>` must be non-empty`, `child LLM `provider` and `model` must be supplied together`, `child model selection is disabled for this tool instance` on `subagent_fork`). `list_subagent_models` and the route check only advertise the **currently loaded** engine/model route (`default_route_catalog`), never invented models. Requesting a model route other than the loaded one refuses with `child LLM route "<p>/<m>" is not allowed for this Session` — selecting a different model is not supported yet.
  - When a child finishes, the parent chat loop's turn-end collector delivers its settlement notice before the parent reply ends (bounded wait on `Notify` up to 90 s with Stop checks). Summary texts match dsh (`finished and will do no further work unless you send it more.`, `was stopped before it finished.`, `ran out of room before it finished.`, `failed before it finished.`). The closing part reproduces the node-verified `pi-ai` block-join quirk: blocks are concatenated with `join("")` and no separator, giving `<summary>Its closing message:<text>` or `<summary>It left no closing message.`. Pressing Stop on the parent turn cancels that owner's running subagents.
- **Subagent control and model listing** (`send_message`, `interrupt_agent`, `list_agents` from `dsh-tool-subagent-control`, and `list_subagent_models` from `dsh-tool-subagent`):
  - `send_message` queues `Agent <owner> sent a message: <message>`; on an idle child it starts a new turn preserving its transcript. Exact outputs/refusals: `message delivered to agent <id>`, foreign parent `subagent "<id>" belongs to another parent session`, unknown target `subagent "<id>" has no supported continuation state and cannot be resumed; choose a different target`.
  - `interrupt_agent` cancels the child's current turn (25 ms cancel-watch bound plus stream drop via `tokio::select!`) while keeping its transcript/inbox resumable via a later `send_message`; it renders `interrupt requested for agent <id>`. Exact foreign-descendant refusal (`subagent "<id>" is not a live descendant of agent "<caller>"`), self-interrupt refusal and unknown-id success behavior match source. Verified `turn_cancel` cannot be wiped by a worker starting late.
  - `list_agents` defaults to `scope: "children"` (optional `descendants` adds ` parent=<id> depth=1`), renders `(no subagents)` or rows `<id> [running|inactive] — <label>` (`running` vs `inactive`), and refuses bad `scope` enum values. `list_subagent_models` renders `<provider> — <name>`, `<provider>/<model> — <name>[: <desc>]` with a `Reasoning efforts:` section, and exact `` `model` requires `provider` `` / non-empty / allowed-route refusals.
  - Direct non-stream `execute_tool` calls without a calling agent context validate schema first and then return exact dsh strings (`subagent tool requires a calling agent (exec.agent was undefined)`, and the corresponding strings for `subagent_fork`/`workflow` and `send_message`/`interrupt_agent`/`list_agents`; `list_subagent_models` returns `cannot discover child LLM routes because the `llm` service is unavailable` outside the loop route context).
- **`workflow`** (`@deepseek-ai/dsh-tool-workflow` + `dsh-workflow-ptc`):
  - Exact node-dumped schema/description (`script` and `meta` required, `args` and `run_in_background` optional; `meta` requires non-empty `name`/`description`, optional `whenToUse` and `phases[{title,...}]`), exact `invalid meta: ...` messages/order and the exact header-body refusal when a script contains `export const meta`. Prompt adds `tool:workflow` section verbatim.
  - Runs the verbatim MIT guest source from `dsh-workflow-ptc` (`assets/workflow_guest.mjs`, `runWorkflowGuest`) inside a real **Node.js child process** (`node` resolved from `/opt/homebrew/bin/node`, `/usr/local/bin/node` or `PATH` — Node.js must be installed for `workflow` to run). The script body executes in `vm.Script` with only `agent`, `parallel`, `pipeline`, `phase`, `log` and `args` exposed (no filesystem, network, timer or Node modules in the VM context). Node syntax errors refuse before execution with `workflow script does not parse: ...`.
  - `agent(prompt, opts)` calls travel over an NDJSON bridge to Rust and execute real child model turns on the loaded `Engine` (offered tools filtered like other depth-1 children). With `opts.schema` the child's text is parsed for a JSON object and checked against `schema` via the shared dsh validator (`const` keyword edge: handled where supported by validator; object-rooted schema enforced). Guest caps follow `dsh-workflow-ptc` Config: `maxConcurrentAgents = clamp(available_parallelism - 2, 1, 16)`, `maxTotalAgents = 1000`, `maxItemsPerCall = 4096`, `syncTimeoutMs = 5000`.
  - Foreground result renders `workflow "<name>" completed (<n> agent[s]).\nReturn value:\n<2-space JS JSON>` (pretty JSON and key order computed by Node `JSON.stringify`), capped at 50,000 UTF-16 code units with `\n… [truncated: <remaining> more characters]`. Stop reasons map to `workflow run was cancelled (<error>)` / `workflow run failed: <error>`; unsupported `agent()` options (e.g. `effort`) surface the exact guest error prefixed `workflow run failed: `.
  - `run_in_background: true` registers a job of kind `workflow` in the shared job registry and returns `workflow "<name>" started in the background as job <jobId>. Its return value arrives with the completion notice; check on it with job_output, stop it with job_kill.` The rendered result is delivered into `job_output` (scoped to the owning chat session); `job_kill` sets the workflow cancel flag and settles the job to `killed`. On foreground cancel, background job kill and every early return, child tasks are aborted/drained, child PTYs are closed and a RAII `NodeGuard` kills and reaps the Node process.
  - **Mode and `is_read_only` classification:** all 7 delegation/workflow tools are classified `is_read_only = true` exactly per Strata `strata-gate.mjs` `READ_ONLY_TOOLS` and its `manualDecision` rule — they are offered in `Read only` and do **not** raise a per-tool approval card in `Ask first`. Safety comes from mode inheritance in the child: in `Chat only` the parent refuses them (`error: tools are disabled in Chat only mode`); in `Read only` children are both offered only read-only tools and blocked at execution time (`error: write tools are disabled in Read only mode`) inside workspace-confined roots. In `Ask first`, non-interactive child turns execute their own non-read tools inside the workspace sandbox without interactive approval cards — this boundary is recorded in the security register and queued for the `W-HARDEN` execution-gate audit.
  - Verification: 4 infra pure/schema tests and 9 app integration/VM tests (real Node child processes, scripted fake `Engine` for child LLM turns), 12 fault injections RED 101 with byte-exact restore (schema/owner/depth/cap/meta/header/cancel/is_read_only guards), and 10/10 stress runs under 4 CPU burner threads with 0 new Node/PTY processes. A live conversation with a real LLM calling `subagent`/`workflow` on a model server is `not_verified` and tracked under Roadmap live E2E.

- **Composer modes** (exact UI labels):
  - `Chat only` — tools disabled.
  - `Read only` — only read-only tools offered/run (`glob`, `grep`, `read`, `read_image`, `skill`, `read_skill_ref`, `todo_write`, `get_goal`, `job_output`, `job_list`, `present`, `ask_user_question`, `terminal_read`, `terminal_list`, `load_workspace_dependencies`, `subagent`, `subagent_fork`, `list_agents`, `send_message`, `interrupt_agent`, `list_subagent_models`, `workflow`; 22 tools per Strata `READ_ONLY_TOOLS` — `bash`, `job_kill`, `web_fetch`, `web_search`, `str_replace_editor`, `edit`/`write`, `terminal_open`/`terminal_send`/`terminal_signal`/`terminal_close`, goal mutations and `cd` are excluded). Child agents spawned by `subagent`/`subagent_fork`/`workflow` inherit `Read only` and refuse non-read tool calls at execution time as well as in their offered schemas.
  - `Ask first` — approval dock asks before mutating/executing calls (`bash` background jobs included) with `Allow` / `Always` / `Deny` choices, except tools classified read-only in Strata `READ_ONLY_TOOLS` (which now includes the 7 delegation/workflow tools — see their section above for how child mode gates apply).
  - `Auto` — tools run without per-call approval prompts while user Stop remains honored.
- **Prompt and context behavior:** a hidden built-in system prompt is always active and states the working folder and tool rules; the system prompt field in Settings is added on top for the user (it does not replace the built-in prompt). Raw `<tool_call>` markup from model text is cleaned before display.

### Skills and slash commands

- The `skill` and `read_skill_ref` tools find and load skills **by name themselves**, searching only the app's `system-skills` and `skills` folders plus explicitly registered custom folders — never Strata's skill folders.
- Built-in command `/compact` compacts the current chat history immediately.
- Every registered skill is also a `/{skill}` slash command. Typing `/` (or a single `/word`) at the start of the composer opens the command palette popup: its **first row is a search input** (`Search commands and skills...`) with matching command and skill options below it (or `No matching commands` when nothing matches). Real GPUI keyboard focus moves into the popup search input when it opens, so typing filters inside the popup instead of piling text into the chat input:
  - **`Up` / `Down`** move the highlighted option with wrap-around (captured before the text input's cursor actions, so focus and selection stay in the popup).
  - **`Tab`** closes the palette and inserts the selected command plus a trailing space into the chat input, with the caret at the end and keyboard focus back in the chat input so you can type extra arguments. Clicking an option row does the same.
  - **`Enter`** closes the palette and runs the highlighted command immediately (loads the skill into the chat when given alone, or compacts for `/compact`).
  - **`Esc`** closes the palette, clears its search field and restores keyboard focus to the chat input; clicking outside the popup or back into the chat input also closes it. `Cmd+Enter` (`Ctrl+Enter` on non-macOS bindings) still sends the draft.
  - Verified by pure filter/reducer unit tests and headless GPUI window tests on `RootView` that simulate real keystrokes and assert focus targets, input values, selection indices and store calls. A screenshot taken by the agent from a live desktop session is `not_verified` (headless test windows cannot capture screenshots); reopen the rebuilt app to confirm on screen.

### Tool cards, chat scrolling and navigation

- One monochrome Outline SVG icon family for tools and a `TurnBlock` tree per message: collapsible `Thinking` (kept after reply finishes, driven by persisted reasoning), assistant text separate from tool groups, latest tool group open by default and earlier groups collapsed with explicit click override.
- `write` and `edit` results render as **compact diffs** (added/removed lines with unchanged middle lines hidden behind `... N unchanged lines ...` gaps).
- **Nested dropdown wheel containment (Model Search):** scrolling inside an open Strata variant dropdown or a Hugging Face file picker list moves **only that dropdown** — the outer results page no longer scrolls in parallel. Scrolling outside the dropdown on the results page still scrolls the page normally while leaving the dropdown untouched. Fixed at the inner scroll boundary with a custom `on_scroll` that stops propagation after GPUI's inner scroll listener has applied the delta (GPUI's default `overflow_y_scroll` listeners do not stop propagation themselves). Verified by 2 headless GPUI window tests dispatching real `ScrollEvent` input (inner offset moves by exact delta while outer stays unchanged; outer-only wheel moves outer while inner stays unchanged), 4 fault injections and 10 repeated runs under CPU load; a live desktop check by the agent is `not_verified` (reopen the rebuilt app to confirm on screen).
- **Chat scrolling:** the conversation column `messages-scroll` sits inside a bounded flex container (the earlier non-flex block wrapper kept it at full content height with `max_offset = 0`). It auto-follows the bottom while pinned, scrolling up with the wheel unpins auto-follow, and the floating `↓` button jumps back to the bottom and re-pins it. Covered by a headless GPUI window test asserting `max_offset > 0`, wheel offset movement on simulated scroll events, and jump-to-bottom offset recovery; a live desktop screenshot from the agent is `not_verified` (reopen the rebuilt app to check visually).
- Copying a message shows a centered `Copied` toast that disappears automatically; messages have a resend/retry button. The non-working top-bar `Choose a model` button was removed.
- Sidebar bottom navigation is vertical (`Library`, `Search`, `Monitor`, `Settings`, `More`) with the active model card below it; `More` opens a flyout **to the right** holding `Chats`, `Engines` and `Skills`.
- The app runs with a system tray icon (monochrome template icon).

## Build and run (macOS)

Requirements:
- macOS on Apple Silicon (primary target; other operating systems are future work).
- Rust toolchain `1.100.1` (pinned in `rust-toolchain.toml`).
- For `.strata` models: Strata app/CLI installed at the standard location (`/Applications/Strata.app/...`) and models present on disk.

Commands (run from this repository root):

```sh
cargo build -p tessari-chat-app        # builds target/debug/tessari-chat-app
cargo run -p tessari-chat-app          # launches the desktop app
cargo test --workspace --all-features  # runs the workspace test suites
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

After pulling new commits, **quit and reopen the app** (or re-run `cargo run -p tessari-chat-app`) so the running window loads the freshly built binary. Both `target/debug/tessari-chat-app` and the release bundle `target/tessari-chat.app` (`just open`) are refreshed from source builds.

### Data locations

Default data root: `~/.tessari.ai/tessari-chat/` (override with the environment variable `TESSARI_CHAT_DATA_ROOT`).

| Path under data root | Contents |
|---|---|
| `db/` | TessariKV database (chats, messages, projects, settings, skills, engine registry) |
| `models/` | Downloaded models (`strata/<model>/` and `tessari.ai/<model>/`) |
| `engines/` | Installed llama.cpp / TurboQuant / Prism engine binaries |
| `skills/` | User-installed skills loaded by `skill` and `/{skill}` |
| `logs/events.log` | App event log (engine events, tool activity and diagnostics) |
| `system-skills/` | System skills folder scanned by the skill loader |

Logs and events are appended to `<data root>/logs/events.log`.

## Architecture

Rust workspace (`crates/*`) with nine crates:

- `tessari-chat-constants` — paths, keyspace names and shared constants
- `tessari-chat-types` — typed identifiers and shared value types
- `tessari-chat-core` — chat domain model and the `Engine` trait
- `tessari-chat-storage` — domain-first repositories and services over TessariKV (with monotonic message timestamps)
- `tessari-chat-infrastructure` — OpenAI-compatible engine adapter, llama.cpp and MLX sidecars, Strata adapter and catalog/installer helpers, dsh-compatible workspace tools (`tools/`)
- `tessari-chat-daemons` — background daemon support
- `tessari-chat-observability` — tracing and logging setup
- `tessari-chat-ui` — GPUI window, typed `AppState` messages and views, tool tree/diff rendering
- `tessari-chat-app` — composition root and `ChatStore` implementation wiring UI, storage and engines

Bundle identifier: `ai.tessari.macos.chat`. Package version: `0.0.1`. License: Apache-2.0 (see [LICENSE](LICENSE)).

## Roadmap

The following items are planned in the project tracker and are **not** yet finished on `dev`:

- Maximal tool and chat hardening pass (`W-HARDEN`, user directive: after all current items — after `W-SCROLL2`): systematic failure-mode audit and fault-injection tests of the tool loop, working folder, sandbox/skills roots, mode/approval enforcement (including non-interactive child approval policy from B6), background job and subagent/workflow cleanup and chat UI interactions, then live model-driven E2E (`G2`) of the full tool surface (including `subagent`/`workflow` delegation and multimodal `read_image` on a vision model).
- Per-family compact packing and presenter cards for every tool family (`U23`), plus brand logo tray mark replacement (the standard brand `T`/mesh template icon is prepared under `docs/brand/`).
- Own parameterized wrapper options exposed in the UI for Strata launch (`user_args`/KV/draft-window overrides) with measured decode-speed parity, and full missing-sidecar downloads for partial model folders.
- TurboQuant `turbo3` / `turbo4` KV cache chips wired to automatic TurboQuant build selection.
- Local model **Server** page under `More` (`GOAL-003`, `W-SRV`): toggleable local server for the active model with OpenAI (`/v1/chat/completions`, `/v1/responses`) and Anthropic (`/v1/messages`) APIs, request statistics and one-click integrations such as Claude Code.
- Longer-term product vision (not implemented): video, image, audio and speech generation models and remote access/tunnel sharing.

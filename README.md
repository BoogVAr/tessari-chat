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
- **Faithful dsh-compatible tool contracts** (`@deepseek-ai/dsh-*` parameter names, ordering, descriptions, prompt sections and refusals). Currently offered: 20 dsh tools (`read`, `write`, `edit`, `glob`, `grep`, `bash`, `job_output`, `job_list`, `job_kill`, `skill`, `todo_write`, `get_goal`, `create_goal`, `update_goal`, `working_directory`, `present`, `read_image`, `web_fetch`, `web_search`, `ask_user_question`) plus our extra **`read_skill_ref`** tool for reading skill reference files (21 schemas total). Argument validation follows the dsh schema validator before domain checks.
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
- **Composer modes** (exact UI labels):
  - `Chat only` — tools disabled.
  - `Read only` — only read-only tools offered/run (`glob`, `grep`, `read`, `read_image`, `skill`, `read_skill_ref`, `todo_write`, `get_goal`, `job_output`, `job_list`, `present`, `ask_user_question`; `bash`, `job_kill`, `web_fetch`, `web_search`, goal mutations and write/`cd` tools are excluded).
  - `Ask first` — approval dock asks before mutating/executing calls (`bash` background jobs included) with `Allow` / `Always` / `Deny` choices.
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

- Full dsh tool surface parity (35 in-scope dsh tools + `read_skill_ref` = 36 schemas; 21 offered now): remaining slices `str_replace_editor`, 6 `terminal_*` tools, `load_workspace_dependencies`, 6 subagent/delegation tools and `workflow`.
- Maximal tool and chat hardening pass (`W-HARDEN`, user directive: after all current items — after B4–B7 and the deferred `W-SCROLL2` dropdown double-scroll): systematic failure-mode audit and fault-injection tests of the tool loop, working folder, sandbox/skills roots, mode/approval enforcement, background job cleanup and chat UI interactions, then live model-driven E2E of the full surface (including multimodal `read_image` on a vision model).
- Per-family compact packing and presenter cards for every tool family (`U23`), plus brand logo tray mark replacement (the standard brand `T`/mesh template icon is prepared under `docs/brand/`).
- Own parameterized wrapper options exposed in the UI for Strata launch (`user_args`/KV/draft-window overrides) with measured decode-speed parity, and full missing-sidecar downloads for partial model folders.
- TurboQuant `turbo3` / `turbo4` KV cache chips wired to automatic TurboQuant build selection.
- Local model **Server** page under `More` (`GOAL-003`, `W-SRV`): toggleable local server for the active model with OpenAI (`/v1/chat/completions`, `/v1/responses`) and Anthropic (`/v1/messages`) APIs, request statistics and one-click integrations such as Claude Code.
- Longer-term product vision (not implemented): video, image, audio and speech generation models and remote access/tunnel sharing.

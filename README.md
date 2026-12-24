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
- **Faithful dsh-compatible tool contracts** (`@deepseek-ai/dsh-*` parameter names, ordering, descriptions, prompt sections and refusals). Currently offered: 11 dsh tools (`read`, `write`, `edit`, `glob`, `grep`, `bash`, `job_output`, `job_list`, `job_kill`, `skill`, `todo_write`) plus our extra **`read_skill_ref`** tool for reading skill reference files (12 schemas total).
- **Shell and background jobs** (`dsh-bash-local` / `dsh-jobs-local` defaults):
  - `bash` requires `description` and `command`, runs `/bin/bash -c` in its own process group, defaults to 120 s timeout (cap 600 s), and moves a foreground command to a background job on timeout (`promoteOnTimeout`) instead of killing it.
  - `run_in_background: true` returns a job id immediately; `job_output` consumes output since the previous read (`wait: true` blocks on a condition variable up to `timeout_ms`), `job_list` lists your session's jobs and `job_kill` terminates a job's process group (SIGTERM then SIGKILL).
  - Long output keeps the UTF-8-safe 64 KB tail per stream and writes the full output to a spill file whose path is reported. Jobs are scoped to their chat session (`job <id> belongs to another session` on cross-session access), with at most 10 active jobs per owner.
- **Composer modes** (exact UI labels):
  - `Chat only` — tools disabled.
  - `Read only` — only look-only tools offered/run (`bash`, `job_kill` and write tools are excluded).
  - `Ask first` — approval dock asks before mutating/executing calls (`bash` background jobs included) with `Allow` / `Always` / `Deny` choices.
  - `Auto` — tools run without per-call approval prompts while user Stop remains honored.
- **Prompt and context behavior:** a hidden built-in system prompt is always active and states the working folder and tool rules; the system prompt field in Settings is added on top for the user (it does not replace the built-in prompt). Raw `<tool_call>` markup from model text is cleaned before display.

### Skills and slash commands

- The `skill` and `read_skill_ref` tools find and load skills **by name themselves**, searching only the app's `system-skills` and `skills` folders plus explicitly registered custom folders — never Strata's skill folders.
- Built-in command `/compact` compacts the current chat history immediately.
- Every registered skill is also a `/{skill}` slash command. The `/` command palette supports keyboard control (intercepts keys before the text editor handles them):
  - **`Up` / `Down`** move the highlighted item with wrap-around (without moving the cursor or scrolling the chat).
  - **`Tab`** inserts the selected command plus a trailing space into the chat input, closes the palette and places the caret after the command so you can immediately type additional text. Clicking a row does the same.
  - **`Enter`** closes the palette and runs the highlighted command immediately (loads the skill into the chat when given alone, or compacts for `/compact`).
  - **`Esc`** dismisses the palette. Outside the palette, `Cmd+Enter` (`Ctrl+Enter`) sends the draft.

### Tool cards, chat scrolling and navigation

- One monochrome Outline SVG icon family for tools and a `TurnBlock` tree per message: collapsible `Thinking` (kept after reply finishes, driven by persisted reasoning), assistant text separate from tool groups, latest tool group open by default and earlier groups collapsed with explicit click override.
- `write` and `edit` results render as **compact diffs** (added/removed lines with unchanged middle lines hidden behind `... N unchanged lines ...` gaps).
- Chat auto-scrolls to the bottom while you are near the bottom (within 24 px), pauses automatic following when you scroll up, and offers a floating `↓` jump-to-bottom button.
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

After pulling new commits, **quit and reopen the app** (or re-run `cargo run -p tessari-chat-app`) so the running window loads the freshly built binary.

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

- Full dsh tool surface parity (35 in-scope dsh tools + `read_skill_ref` = 36 schemas): `get_goal`/`create_goal`/`update_goal`, `working_directory`, `present`, `read_image`, `web_fetch`/`web_search`, `ask_user_question`, `str_replace_editor`, `terminal_*`, `load_workspace_dependencies`, subagent delegation tools and `workflow`. Strata skill-file and chat-surface refinements continue alongside.
- Per-family compact packing and presenter cards for every tool family (`U23`), plus brand logo tray mark replacement (the standard brand `T`/mesh template icon is prepared under `docs/brand/`).
- Own parameterized wrapper options exposed in the UI for Strata launch (`user_args`/KV/draft-window overrides) with measured decode-speed parity, and full missing-sidecar downloads for partial model folders.
- TurboQuant `turbo3` / `turbo4` KV cache chips wired to automatic TurboQuant build selection.
- Local model **Server** page under `More` (`GOAL-003`, `W-SRV`): toggleable local server for the active model with OpenAI (`/v1/chat/completions`, `/v1/responses`) and Anthropic (`/v1/messages`) APIs, request statistics and one-click integrations such as Claude Code.
- Longer-term product vision (not implemented): video, image, audio and speech generation models and remote access/tunnel sharing.

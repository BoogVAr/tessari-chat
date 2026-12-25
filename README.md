<p align="center">
  <img src="docs/brand/logo.svg" width="96" alt="Tessari Chat logo">
</p>

# Tessari Chat

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
  <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-1.100.1-orange.svg" alt="Rust 1.100.1"></a>
</p>

Native macOS desktop app for chatting with local LLMs and running agent tools in your working folder. Built in Rust with GPUI for people who want local models, file and shell tools, skills and an optional local API server in one desktop window.

Version `0.0.1` · Apache-2.0 · active development on branch `dev` · [Руководство на русском](docs/chat-and-engines-guide.md).

## Features

- Runs local models through llama.cpp, TurboQuant, Prism (Bonsai GGUF), MLX and Strata sidecars, and detects Ollama endpoints. Per-model context and KV-cache settings persist between launches, and a local TurboQuant binary installer handles `turbo3` and `turbo4` KV cache modes.
- Searches and downloads GGUF/MLX files from Hugging Face (`All` and `Tessari.AI` tabs) and installs official Strata families from grouped cards (`Strata` tab). Installed sizes reflect real bytes on disk.
- Gives each chat its own working folder for file and shell tools, with 39 tool schemas (35 dsh-compatible tools plus `read_skill_ref`, `draw_table`, `NotebookEdit` and `ReportFindings`), shell background jobs, persistent PTY terminals, web fetch/search, session goals, subagents and Node.js workflows.
- Offers four composer modes: `Chat only` (no tools), `Read only` (24 read-only tools), `Ask first` (per-call approval cards with `Allow` / `Always in chat` / `Deny`) and `Auto` (tools run without per-call prompts, with a focused subset of up to 6 tool schemas per turn and Stop always honored).
- Loads skills by name with `skill` and `read_skill_ref`, provides `/compact` and `/{skill}` slash commands in a `/` palette with keyboard navigation, and renders tool activity as collapsible cards with diffs, bounded previews, error excerpts and inline `draw_table` tables.
- Skills can be turned off per skill on the Skills page (`NavSection::Skills`) with an accessible `Role::Button` toggle showing non-color text `[*] Enabled` or `[-] Disabled` (border and `Theme` tokens, `More` stays 4 items). The enabled flag is stored on the existing TessariKV skills registry row keyed by `source:path` (so same-name skills in different scopes are independent), defaults to enabled (`true`) for existing rows, and survives rescan and store reopen. Disabled skills are excluded from slash palette completions and from the `<available_skills>` prompt catalog and sandbox skill roots; explicit `/disabled-skill` use (with or without arguments) shows a local non-color notice bar `Skill '<name>' is disabled in Settings` with zero LLM user messages, zero skill file loads and zero stream starts, and store/tool `skill` and `read_skill_ref` calls (including live disk-search fallback) are refused without leaking the skill body. Cards also render visible load/validation error text (`! Load/validation error: ...`) when `SKILL.md` is missing or lacks a valid skill name; `tool_specs()` stays 39 tools unchanged. Verified with storage reopen tests, store/tool tests and headless `RootView` `debug_bounds` click tests; manual VoiceOver verification is `not_verified`.
- Adds an in-memory per-chat message send queue: composer sends while a turn is streaming go into that chat's FIFO queue (draft and attachments clear immediately, `0` user rows written before dispatch) and drain one by one through the existing `stream_reply` path only on normal turn completion at worker stream close. Every item exposes `Now` (`Send now` aria: cancels the running turn via `cancel_reply` when busy and starts the selected item once the cancelled stream closes, never overlapping turns; sends immediately with no cancel when idle), `Up to` (`Send everything up to this message` tooltip and aria: runs head through the selected item inclusive in FIFO order one turn at a time and leaves later tail items queued), `All` per item and `Send all` in the header (drains the full FIFO sequentially), and `Del` (`Delete` aria: removes only that item with `0` LLM sends). The compact right-edge card sits directly above the composer (320 px max width, bounded 220 px internal scroll list, `0` overlap area with composer input and send/stop buttons verified via `debug_bounds`), collapses into a non-color `Queue: N` pill with `[-]` and `[+]` buttons, and remembers manual collapse during the session (`0` forced re-open on new arrivals). Queue state is per `ChatId` in memory for the app session (preserved across switching chats, never sent into another chat, not persisted across app restarts). Explicit Stop cancels the current turn and pauses auto-drain once; idle composer send always bypasses the queue immediately. Shared `Theme` tokens, `Role::Button` and `aria_label` on every button; `More` stays 4 items. Verified with pure state tests, real `StorageStore` + scripted `Engine` DB tests and headless `RootView` `debug_bounds` click tests; manual VoiceOver verification is `not_verified`.
- Compacts the bottom sidebar bar and `More` popup menu rhythm on shared `Theme` spacing tokens (`R-009`): the 5 bottom rows (`Library`, `Search`, `Monitor`, `Settings` and `More` trigger) render at a fixed 32 px height (down from 48 px baseline; derived as `2*space_1 + 2*space_3` = 32 px with `space_1` vertical equivalent 4 px) and a 4 px (`space_1`) bar gap (bottom bar height 176 px vs 256 px baseline). `More` flyout items render at a fixed 28 px height (down from 42 px baseline; `2*space_1 + space_3 + space_2` = 28 px, keeping the 28 px hit-height floor) inside an 8 px rounded (`radius_interactive`) card of width 188 px with 4 px (`space_1`) outer inset and 4 px (`space_1`) row gap (token-based, replacing the raw 2 px literal; card height ~134 px vs 184 px baseline). Rows use 8 px (`space_2`) horizontal padding, an 8 px (`space_2`) icon-label gap, a fixed 16 px (`space_4`) icon slot and a fixed 12 px (`space_3`) right chevron slot with shrinkable labels (`flex_1` + `min_w_0`), so labels never shift horizontally across rows or when weight changes. Selected state is non-color via `FontWeight::BOLD` versus `FontWeight::NORMAL` (`R-003`) on both the bottom rows and the `More` trigger and `More` items. `More` stays 4 items (`Chats`, `Engines`, `Skills`, `Server` from `sidebar_more_nav()`) and clicking each item navigates to the exact same `NavSection` and closes the flyout. All rows keep `Role::Button` / `Role::MenuItem` and non-empty `aria_label`, the card keeps `Role::Menu`, and spacing tokens are identical between `Theme::dark()` and `Theme::light()`. Closing works via outside click (`on_mouse_down_out` -> `CloseSidebarMore`), choosing an item or dispatching `CloseSidebarMore`; because of pre-existing event order (`on_mouse_down_out` on the card before the trigger `on_click` toggle), physically clicking the `More` trigger a second time while open leaves it open (preserved existing behavior, documented in `02_questions.md` `Q-MORE-TRIGGER-OUTSIDE-ORDER`); Escape is not bound to `More` and is not claimed as a dismissal path. Verified with pure token tests and headless `RootView` `debug_bounds` click tests at 1280x1000 and 760x640 viewports; manual VoiceOver verification is `not_verified`.
- Adds SSH remote host management and per-chat local or remote working folder choice: a new `SSH` tab inside the `Settings` left rail (`More` stays exactly 4 items `Chats`, `Engines`, `Skills`, `Server`) opens an `SSH hosts` page with empty-state card `No SSH hosts yet` and helper `Connect to a remote host over SSH to create and run projects on it`, a `+ Add host` button, host cards with `user@host` subtitle and port, non-color status text (`Not tested` default, `Connected` or `Error: ...` after a `Test` probe, never color-only) and a confirmed delete that removes only the local DB row and never touches remote files. The `Add host` flow uses shared `page_tab_button` segmented tabs (`page_tabs.rs` style on `Theme` tokens) `Add from ~/.ssh/config` (default active) and `Add manually`. Config preview reads `~/.ssh/config` strictly read-only via `File::open` only on explicit user click (`NotFound` returns an empty list without creating a file; `~/.ssh/config` is never written or created), skips `Include` without opening included files, excludes `Host *` and any `*`/`?` wildcard aliases and does not merge global defaults, supports multi-alias lines, comments and `Key=value` or `Key value` forms, and offers concrete validated aliases with `user@host` subtitle, per-row `Add` button (replaced by `Added` text with case-insensitive name and in-flight dedupe) and a `Refresh` button. `Add manually` provides persistent labels for Name, Hostname, Port (default `22`, bounds `1..=65535`), optional Username and optional Identity file path, with inline non-color `Error: ...` text and `0` store saves on invalid port or hostile input while preserving typed values. Input validation rejects leading `-`, whitespace and shell metacharacters in host/username/alias and refuses option injection such as `-oProxyCommand=...`; no SSH passwords, passphrases or private key file bytes are ever stored (only the `IdentityFile` path string). SSH execution (`ssh_transport.rs`) invokes system `ssh` via `tokio::process::Command` argument vector only (no outer shell, no `/bin/sh -c`), always passing `-o BatchMode=yes`, `-o ConnectTimeout=10`, `-p <port>`, optional `-i <path>` and `--` before `user@host`, wrapping the remote command as `cd <quoted_dir> && exec bash -c <quoted_command>` with tested POSIX single-quote escaping (`shell_quote`), with `.stdin(Stdio::null())`, `.kill_on_drop(true)`, bounded overall `tokio::time::timeout` and control-normalized `<=300` character stderr excerpts mapped to typed non-secret categories (`InvalidTarget`, `Unreachable`, `AuthFailed`, `Timeout`, `RemoteExit`, `CommandFailed`). Host-key checking keeps user ssh defaults (`StrictHostKeyChecking` is never disabled). In the chat `folder_bar` a working-location chip shows `Local` (default for all new and pre-existing chats) or `Remote: <name>` and opens a panel with `Local` / `Remote` tabs, SSH host selector, remote directory input (`/` absolute required; `~`, relative paths, `..` segments and control chars are refused with inline `Error: ...` text and `0` store writes), `Browse` listing (capped at 500 entries) and `Use remote folder` apply. The per-chat `remote_target` persists in TessariKV (`skip_serializing_if` omits `None` so legacy rows decode to local without migration) and is enforced at the `stream_reply` tool loop immediately after `gate_denial` and before MCP, todo, delegation, user-question and local tool branches: for `Remote` chats only `bash` executes through `SshTransport` inside `remote_dir` (MVP supported remote subset is `bash` only; `remote_dir` is never passed into the local sandbox `resolve_roots`), while all other 38 offered `tool_specs()` tools and any missing host, bad arguments or transport failure return an explicit non-color refusal/error containing `(0 local commands executed)` with zero local commands or file writes and no local `cd` persistence. Switching back to `Local` persists `None` and restores local execution without deleting remote files; `Local` and `Worktree` (`GOAL-012`) behavior on local chats is unchanged (`Q-REMOTE-SSH-STRATEGY-COMPOSE`: combining `Worktree` with remote folders is deferred from MVP). All UI store and SSH calls run off the UI thread via `cx.spawn` and tokio `bridge` (`0` `block_on` on UI thread). Verified with pure parser/validator and reducer tests, real TessariKV reopen tests, fixture executable scripts recording exact `argv` in temp dirs (`0` network SSH in automated tests), real `stream_reply` integration tests with scripted transports covering all 38 refusals and transport-failure zero-local-side-effect cases, `StorageStore` bridge tests and headless `RootView` `debug_bounds` simulated-click window tests (`0` overlap on tabs/controls, `More` 4 items). Live SSH connections to user hosts and manual VoiceOver screen-reader walkthrough are `not_verified`.
- Adds a per-chat execution strategy selector beside the composer `Working folder` control (`GOAL-012`): a compact `composer-strategy-chip` showing `Local` by default (or `Worktree` when active, `Preparing...` while creating) opens a 280 px dropdown card with `Local` (`Work directly in the project directory`) and `Worktree` (`Work in an isolated Git worktree of this project`). Selection uses non-color check glyph plus `FontWeight::BOLD` versus `FontWeight::NORMAL` (`R-003`), `Role::Button` and non-empty `aria_label` and shared `Theme` tokens (`R-009`), with `0` `debug_bounds` overlap area with composer input and send button (self-overlap control > 0) and `More` staying 4 items. When the chat working folder is not a Git repository, `Worktree` is disabled and displays the exact reason `The current project is not a Git repository.` and clicking it issues `0` worktree-create store calls (verified by simulated clicks). Worktrees use branch `tessari/chat-<chat-uuid>` from strict `[A-Za-z0-9._-]` slugs (max 64 chars) and target `<data root>/worktrees/<repo-slug>/<chat-uuid>` outside the main checkout, invoking `git worktree add <dir> -b <branch>` as argv only without `--force` or `-B` (`tokio::process::Command` with bounded timeout, `kill_on_drop(true)`, `~/.gitconfig` untouched and errors redacted to `****` before a 300-character cap). Under `Worktree`, `stream_reply` routes its birth-site `working_dir` (and therefore `resolve_write_inside` `roots[0]`) to the worktree folder so file writes and `bash` run inside the worktree while skill folders stay read-only extra roots; the tool `cd` updates only turn-local cwd and does not overwrite the stored project `working_dir`. Switching back to `Local` restores the project folder and leaves the worktree directory and branch intact (never auto-deleted; remove manually with `git worktree remove <dir>` when you no longer need it). If a recorded worktree folder vanished on disk, the turn refuses before any model or tool call with non-secret notice `Git worktree folder is unavailable for this chat` (0 engine calls, 0 main-checkout writes, never silently recreating the folder). Strategy and worktree path persist per chat in TessariKV (`local` default omitted in row JSON so legacy chats load `Local`) and survive real store reopen; store calls run via nonblocking `cx.spawn` and tokio `bridge` (`0` `block_on` on UI thread), and bridge failures keep `Local`, keep composer draft text and show inline non-secret error text with next steps. Verified with pure reducer tests, real `StorageStore` git-bridge and `stream_reply` tool-write isolation tests and headless `RootView` `debug_bounds` window tests; manual VoiceOver verification is `not_verified`.
- Exposes a local model server from `More` -> `Server` with OpenAI-compatible (`/v1/chat/completions`, `/v1/models`, Responses API) and Anthropic (`/v1/messages`) endpoints plus health checks, API-key and `Host` guards, rate limits and per-app connection helpers, and includes an MCP client (stdio, Streamable HTTP, OAuth 2.1 PKCE, `Settings` -> `MCP`, `/mcp`).
- Sidebar chat rows stay strictly single-line: long titles clip at rest and scroll horizontally on hover over an overflowing title (about 300 ms dwell, about 40 px/s speed, clamped at overflow with an end hold, and instant reset on unhover), while a compact relative-age label from `updated_at` and the existing rename and delete buttons stay fixed and non-overlapping with row height unchanged. After the short dwell an adjacent popover card (`Role::Tooltip`, `Theme` tokens) appears to the right of the row without intersecting it or stealing keyboard focus: a bold one-line ellipsized chat title (bounded 420 px max width) plus real project name and `working_dir` (or `Last updated` fallback) context lines. Leaving the row dismisses the card, switching rows resets its dwell, clicking a row still switches chats, and reduced-motion or keyboard-focus static mode keeps text offset 0 with full context in the card. `More` stays 4 items. Verified with pure `tick` tests and headless `RootView` `debug_bounds` tests; manual VoiceOver walkthrough is not verified yet.
- Cloud providers work end-to-end from Launch (`Active model`): segmented `Local model` (default, local controls unchanged) and `Cloud provider` tabs, and a `Cloud providers` management page inside Launch (`Manage providers` / `Back to launch`) with compact monochrome outline SVG logo chips (`currentColor` tinted by theme, 14px). Add/edit/delete profiles with a password-masked `API Key` input and `Saved key: ****` (blank or `****` on edit keeps the stored key; literal `****` is never stored), `Base URL` with a non-blocking cleartext HTTP warning on non-loopback `http://`, 3-state non-color `Test connection` (`Key verified` / `Key invalid` / `Not verified: ...`), `Fetch models` and automatic model pull after `Save` (failed or empty fetches keep cached models), model filter and picker plus manual `Model ID`, and `Connect cloud model` which installs the cloud `Engine` into the shared `active` slot and updates the status label. Presets include OpenRouter (`https://openrouter.ai/api/v1`, `/key` check) and both Kimi modes: Kimi Subscription (`https://api.kimi.ai/coding/v1` OpenAI default with selectable Anthropic family, `https://api.kimi.ai/coding/` roots normalized to `/coding/v1`, live `/models` pull, default `k3.2-flash`, China `kimi.com` alternatives) and Kimi Platform (`api.moonshot.ai` vs `moonshot.cn` keys not interchangeable), plus 22 more well-known providers: OpenAI, Anthropic, Gemini, DeepSeek, Groq, xAI, Mistral, Qwen, MiniMax, NVIDIA NIM, Hugging Face Inference Providers (key verified via `whoami-v2`), Meta Model API, Z.AI (GLM), SiliconFlow, Volcengine Ark (Doubao), StepFun, DeepInfra, Requesty, Ollama Cloud, AI/ML API, Eden AI and Vercel AI Gateway (25 built-in presets total, see the [preset matrix](#cloud-providers)). For providers whose model list is a public catalog served without checking the key (`DeepInfra`, `Requesty`, `Ollama Cloud`, `AI/ML API`, `Eden AI`, `Vercel AI Gateway`), `Test connection` honestly reports `Not verified: public model catalog` with next steps instead of a false `Key verified`, while model pull still works live. A persistent data-egress notice is shown on the Cloud tab and Manage page. Verified on loopback HTTP/SSE mocks and headless GPUI `RootView` window tests; live checks with your own API key can be run when you supply the key, and live calls without a user key remain `not_verified`.

## Prerequisites

- macOS on Apple Silicon (primary target; other platforms are future work).
- Rust toolchain `1.100.1`, pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (install via `rustup` if missing).
- Optional: Strata app/CLI at `/Applications/Strata.app/...` with models on disk, only if you run `.strata` models.
- Optional: Node.js on `PATH` (or `/opt/homebrew/bin/node` / `/usr/local/bin/node`), only for the `workflow` tool.

## Quick start

Installation from source uses Cargo (no published prebuilt release binary or Homebrew package yet):

```sh
cargo build -p tessari-chat-app
cargo run -p tessari-chat-app
```

To also produce a macOS app bundle at `target/tessari-chat.app` (bundle id `ai.tessari.macos.chat`):

```sh
sh deploy/macos/build-app-bundle.sh
```

After pulling new commits, quit and reopen the app (or run `cargo run -p tessari-chat-app` again) so the window runs the freshly built binary. Full build notes are in [Development and data locations](docs/development.md).

## Usage

1. Open **Model Search** (`Search` in the sidebar) or **Library** to find and download a model, or open **Engines** (`More` -> `Engines`) to inspect installed engines and sidecars.
2. Select and launch a model from the **Active model** panel (or an engine entry on **Engines**); context size and KV-cache chips stay saved for that model.
3. Open a chat and check its working folder in the composer bar: file writes and shell commands run inside that folder.
4. Choose a composer mode (`Chat only`, `Read only`, `Ask first` or `Auto`) and type a message. In `Ask first`, approve or deny tool calls in the approval card; press **Stop** at any time to cancel the turn.
5. Type `/` at the start of the composer for commands and skills (`Tab` inserts, `Enter` runs, `Esc` closes), or open **More** -> `Server` to serve the loaded model over HTTP.
6. For a cloud model, open the `Cloud provider` tab in **Active model**, click **Manage providers**, choose a logo preset (for Kimi Code subscription paste your key for `Kimi (Subscription)` and keep `Model ID` `k3.2-flash`), enter the key and **Save** (saves masked and pulls models), then **Back to launch**, pick or type a model and press **Connect cloud model**.

Tool behavior and limits per mode are documented in [Chat, tools and skills](docs/chat-tools-and-skills.md).

## Configuration

- **Data root:** `~/.tessari.ai/tessari-chat/` by default. Override with the `TESSARI_CHAT_DATA_ROOT` environment variable before launching the app.
- **Subdirectories:** `db/` holds **only** TessariKV database files. Beside `db/` sit `models/` (default model downloads), `engines/` (installed engine binaries), `skills/` and `system-skills/`, and `logs/` (`logs/events.log` event and tool diagnostics).
- **Legacy cleanup on startup:** if an older build placed `engines/` or `logs/` inside `db/`, startup moves their contents to `<data root>/engines/` and `<data root>/logs/` with atomic same-volume renames that never overwrite existing files, updates engine registry paths for moved folders, and removes the legacy subfolders only once empty.
- **Models download folder override:** `Settings` -> `Models` sets `models_dir` for new downloads and scans. It never moves the database, skills or engines, and in-progress downloads finish in the folder they started in.
- **Local server settings:** port, API prefix, API key and CORS origin live on `More` -> `Server` -> `Configuration`; non-loopback binds require a non-empty API key.

See the [data locations table](docs/development.md#data-locations) and [local server reference](docs/cloud-and-local-server.md) for details.

## Cloud providers

The Launch `Cloud provider` tab and `Manage providers` page offer 25 source-verified built-in presets plus `custom` for any OpenAI-compatible or Anthropic Messages endpoint. All presets use monochrome outline SVG logos and OpenAI chat (`POST {base}/chat/completions` with `Authorization: Bearer`), except Anthropic (`x-api-key` on `/messages`); `kimi-subscription` supports both wire families. API keys are masked as `****`.

| Preset ID | Default Base URL | Region alternatives | Key / model check |
|---|---|---|---|
| `openrouter` | `https://openrouter.ai/api/v1` | none | Bearer `/key` endpoint |
| `kimi-subscription` | `https://api.kimi.ai/coding/v1` | `https://api.kimi.com/coding/v1` | Auth-checked `/models` pull |
| `moonshot` | `https://api.moonshot.ai/v1` | `https://api.moonshot.cn/v1` | Auth-checked `/models` pull |
| `openai` | `https://api.openai.com/v1` | none | Auth-checked `/models` pull |
| `anthropic` | `https://api.anthropic.com/v1` | none | Auth-checked `/models` pull |
| `gemini` | `https://generativelanguage.googleapis.com/v1beta/openai` | none | Auth-checked `/models` pull |
| `deepseek` | `https://api.deepseek.com/v1` | none | Auth-checked `/models` pull |
| `groq` | `https://api.groq.com/openai/v1` | none | Auth-checked `/models` pull |
| `xai` | `https://api.x.ai/v1` | none | Auth-checked `/models` pull |
| `mistral` | `https://api.mistral.ai/v1` | none | Auth-checked `/models` pull |
| `qwen` | `https://dashscope-intl.aliyuncs.com/compatible-mode/v1` | `https://dashscope.aliyuncs.com/compatible-mode/v1` | Auth-checked `/models` pull |
| `minimax` | `https://api.minimax.io/v1` | `https://api.minimaxi.com/v1` | Auth-checked `/models` pull |
| `nvidia` | `https://integrate.api.nvidia.com/v1` | none | Auth-checked `/models` pull |
| `huggingface` | `https://router.huggingface.co/v1` | none | HF `whoami-v2` key check |
| `meta` | `https://api.meta.ai/v1` | none | Auth-checked `/models` pull |
| `zai` | `https://api.z.ai/api/paas/v4` | `https://open.bigmodel.cn/api/paas/v4` | Auth-checked `/models` pull |
| `siliconflow` | `https://api.siliconflow.com/v1` | `https://api.siliconflow.cn/v1` | Auth-checked `/models` pull |
| `volcengine-ark` | `https://ark.cn-beijing.volces.com/api/v3` | none | Auth-checked `/models` pull |
| `stepfun` | `https://api.stepfun.com/v1` | none | Auth-checked `/models` pull |
| `deepinfra` | `https://api.deepinfra.com/v1/openai` | none | Public catalog: pull yes, Test soft `Not verified` |
| `requesty` | `https://router.requesty.ai/v1` | none | Public catalog: pull yes, Test soft `Not verified` |
| `ollama-cloud` | `https://ollama.com/v1` | none | Public catalog: pull yes, Test soft `Not verified` |
| `aimlapi` | `https://api.aimlapi.com/v1` | none | Public catalog: pull yes, Test soft `Not verified` |
| `edenai` | `https://api.edenai.run/v3` | none | Public catalog: pull yes, Test soft `Not verified` |
| `vercel-gateway` | `https://ai-gateway.vercel.sh/v1` | none | Public catalog: pull yes, Test soft `Not verified` |

Excluded from one-click presets (still connectable via `custom` where OpenAI-compatible): Azure (`YOUR-RESOURCE` hostname placeholder required), ChatGPT subscription OAuth sign-in, Perplexity (official Sonar Chat Completions deprecated 2026-09-27 per vendor docs), Together / Fireworks / Cohere (WAF 403 or base ambiguity on unauthenticated checks from this environment), GitHub Models (`/inference/models` returns unauthenticated `200 OK` text — fail-open probe risk). Live paid calls without a user-supplied key remain `not_verified`.

## Documentation

| Page | Contents |
|---|---|
| [Documentation index](docs/README.md) | All documentation pages with descriptions |
| [Chat and engines guide (Russian)](docs/chat-and-engines-guide.md) | Full Russian user guide, including MCP setup |
| [Engines and models](docs/engines-and-models.md) | Local engines, TurboQuant KV cache, Strata options, model search and download folder |
| [Chat, tools and skills](docs/chat-tools-and-skills.md) | Tool contracts, modes, terminals, subagents, workflows, skills and tool cards |
| [Cloud providers and local server](docs/cloud-and-local-server.md) | Launch Local/Cloud tabs, Cloud providers page, presets and Kimi modes, storage/Test/Fetch, cloud chat bridge and local HTTP server |
| [Architecture](docs/architecture.md) | Crate layout and module responsibilities |
| [Development and data locations](docs/development.md) | Build commands, quality gates and on-disk data layout |
| [Roadmap](docs/roadmap.md) | Forward-looking planning notes snapshot |

## Architecture

Tessari Chat is a Rust workspace of nine crates under `crates/`: `constants`, `types`, `core` (domain types and the `Engine` trait), `storage` (domain services over TessariKV), `infrastructure` (HTTP/SSE engines, sidecars, tools, local server, MCP runtimes), `daemons`, `observability`, `ui` (GPUI views and typed `AppState` messages) and `app` (composition root and `ChatStore` bridge between the UI, storage and engines). See [Architecture](docs/architecture.md) for the full crate-by-crate breakdown.

## Development

Run from the repository root:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo build -p tessari-chat-app
```

All four commands must exit `0`. See [Development and data locations](docs/development.md#quality-gates-and-code-checks) for the full check list.

## Roadmap

Planned work, tracked in the goal queue and not yet shipped on `dev`:

- Cloud provider live API-key checks with your own key when you choose to run them (the feature ships on `dev`; live calls without a user key stay `not_verified`).

Older planning notes are kept in [Roadmap and planning notes](docs/roadmap.md).

## Contributing

Contributions and bug reports are welcome while the app is in early development on `dev`. Open a GitHub issue to discuss larger changes before starting a pull request.

1. Branch off `dev`.
2. Keep commits small and focused; use commit subjects in the form `type(scope): summary` (72 characters or fewer).
3. Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` and `cargo test --workspace` before opening a pull request. Tests must use temporary directories and loopback `127.0.0.1` fixtures rather than real API keys or paid endpoints.
4. Include reproduction steps in bug reports and attach relevant lines from `logs/events.log` after removing API keys and private paths.

## Security

- Provider API keys are stored locally in the app's TessariKV database and masked as `****` in views and `Debug` output. Never commit real API keys or tokens to the repository.
- The local HTTP server binds `127.0.0.1` by default, requires an API key before binding to a non-loopback address, and checks `Host` headers. `web_fetch` blocks credentialed URLs and private addresses and refuses cross-origin redirects.
- To report a vulnerability, open a GitHub issue or contact the maintainer privately **without** pasting API keys, tokens or other secrets into the issue text.

## License

Licensed under the Apache License 2.0 — see [LICENSE](LICENSE).

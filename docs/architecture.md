# Architecture

Crate layout and module boundaries of the Rust workspace (moved from `README.md`, `verified` layout overview). See [Development and data locations](development.md) for build commands and the [documentation index](README.md) for all pages.

## Crate layout and workspace boundaries

Rust workspace (`crates/*`) with nine crates:

- `tessari-chat-constants` — paths, keyspace names, shared constants and pure `models_dir` path/validation helpers (`models_dir.rs`)
- `tessari-chat-types` — typed identifiers and shared value types
- `tessari-chat-core` — chat domain model and the `Engine` trait
- `tessari-chat-storage` — domain-first repositories and services over TessariKV (with monotonic message timestamps; includes `mcp_servers` domain with `McpServersService` CRUD, reopen persistence, masked `McpServerView` DTOs and redacted `Debug` for internal config records)
- `tessari-chat-infrastructure` — OpenAI-compatible engine adapter, llama.cpp and MLX sidecars, Strata adapter and catalog/installer helpers, dsh-compatible workspace tools (`tools/`), in-process local model HTTP API server (`server/`, OpenAI + Responses + Anthropic protocols), pure MCP JSON config import/export parser and connect-time variable expansion (`mcp/config.rs`), and dual-era MCP stdio (`mcp/stdio*.rs`, process-group teardown, `server/discover` negotiation with legacy fallback, modern `_meta`, cancellation and secret redaction) and Streamable HTTP (`mcp/http*.rs`, modern stateless and legacy session modes, session re-init, JSON/SSE response correlation, `Mcp-Method`/`Mcp-Name`/`Mcp-Param-*` headers, static header auth and cross-origin redirect refusal) client runtimes behind a 2-variant `McpConnection` (`mcp/session.rs`), plus an OAuth 2.1 relying-party PKCE client (`mcp/oauth*.rs`, `oauth_client_flow.rs`: discovery and issuer/S256 checks, DCR/CIMD/manual client_id priority, loopback callback with `state`/`iss` checks, token refresh with rotation and `invalid_grant` no-retry)
- `tessari-chat-daemons` — background daemon support
- `tessari-chat-observability` — tracing and logging setup
- `tessari-chat-ui` — GPUI window, typed `AppState` messages and views, tool tree/diff rendering, `Settings` -> `MCP` management page (`views/settings_mcp*.rs`) with pure `mcp_state.rs` reducer, `Market` catalog tab (`mcp_market.rs` and `views/settings_mcp_market*.rs`) and key-value env/header row editors (`mcp_kv.rs` and `views/settings_mcp_kv.rs`) and per-server `Tools` switch panel (`mcp_tools_panel.rs` and `views/settings_mcp_tools_panel.rs`) and `/mcp` slash command parsing (`commands.rs`), plus `Settings` -> `Models` models-folder screen (`views/settings_models_dir.rs`)
- `tessari-chat-app` — composition root and `ChatStore` implementation wiring UI, storage and engines (includes MCP bridge CRUD/import/healthcheck/OAuth methods over `McpManager` and `McpServersService`, secret-preserving edit merge and shutdown bridging in `mcp_bridge.rs` / `store.rs`, and namespaced `mcp__` chat tool offer/routing/execution in `mcp_tools.rs` and per-tool enable preferences in `mcp_tool_prefs.rs`)

Bundle identifier: `ai.tessari.macos.chat`. Package version: `0.0.1`. License: Apache-2.0 (see [LICENSE](../LICENSE)).

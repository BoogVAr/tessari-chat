<p align="center">
  <img src="docs/brand/logo.svg" width="96" alt="tessari-chat logo">
</p>

<h1 align="center">tessari-chat</h1>

Desktop application for running local LLM models. Built with Rust + GPUI; macOS is the first target, other operating systems are planned.

## Vision

- Fast local chats with real tokens/sec metrics (inspired by strata)
- Pluggable inference engines — easy to install and update: llama.cpp (pinned tags), TurboQuant, Prism (Bonsai GGUF), Atomic Engine, MLX, Strata; GGUF default engine is user-selectable
- Connections to servers and popular agents
- Video, image, audio and speech generation models
- HuggingFace model downloads
- Own chats and skills inside the app
- UI: airy, maximally modern and functional

## Status

v0.1 in progress — the app shell runs on macOS: chat UI with streaming replies and live tokens/sec, TessariKV-backed persistence, pluggable engine adapters. License: Apache-2.0 (see LICENSE).

## Build and run (macOS)

Requires Rust (see `rust-toolchain.toml`) and macOS 14+.

```sh
cargo build --release
cargo run --release            # launches the app
cargo test --workspace         # tests
cargo fmt --all --check && cargo clippy --workspace --all-targets --all-features -- -D warnings
```

Data lives in `~/.tessari.ai/tessari-chat/` (database in `db/`; override the root with `TESSARI_CHAT_DATA_ROOT`).

## Architecture

Rust workspace (`crates/`), nine crates following a structure canon: `constants`, `types`, `core` (chat domain + the `Engine` trait), `storage` (domain-first, TessariKV durable backend + settings in-DB), `infrastructure` (OpenAI-compatible remote adapter, llama.cpp and MLX sidecars, echo fallback), `daemons`, `observability`, `ui` (GPUI), `app` (composition root).

Engines are pluggable behind `core::engines::Engine`: connect to strata / atomic-chat / ollama / LM Studio via the OpenAI-compatible adapter, or manage local `llama-server` / `mlx_lm.server` sidecars. Until an engine is configured, an echo fallback answers so the chat UX is end-to-end.

Bundle identifier: `ai.tessari.macos.chat`. Version 0.0.1.

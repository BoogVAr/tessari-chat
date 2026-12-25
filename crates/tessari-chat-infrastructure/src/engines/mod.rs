//! Engine adapters: remote OpenAI-compatible clients and managed sidecars.

mod echo;
mod install;
mod llamacpp;
pub mod manifest;
mod manifest_turboquant;
mod mlx;
mod openai;
pub mod paths;
mod registry;
pub mod sidecar;
mod sse;
mod strata;
pub mod strata_catalog;
mod strata_config;
pub mod strata_download;
pub mod strata_download_stream;
pub mod strata_models;
pub mod strata_plan;
mod strata_process;
pub mod strata_python;
mod strata_vision;
mod wire_history;

pub use echo::EchoEngine;
pub use install::{
    install_llamacpp, latest_release, list_releases, remove_install, server_binary_name,
    smoke_version, InstalledLlamaCpp, LlamaCppRelease, ReleaseAsset, ReleaseInfo,
};
pub use llamacpp::LlamaCppEngine;
pub use mlx::{resolve_python, MlxEngine};
pub use openai::OpenAiCompatibleEngine;
pub use registry::EngineRegistry;
pub use strata::{resolve_strata, StrataDrafting, StrataEngine, StrataOptions};
pub use wire_history::{decode_tool_turn_record, encode_tool_turn_record, DecodedToolCall};

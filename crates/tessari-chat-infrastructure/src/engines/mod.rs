//! Engine adapters: remote OpenAI-compatible clients and managed sidecars.

mod llamacpp;
mod openai;
mod registry;
mod sse;

pub use llamacpp::LlamaCppEngine;
pub use openai::OpenAiCompatibleEngine;
pub use registry::EngineRegistry;

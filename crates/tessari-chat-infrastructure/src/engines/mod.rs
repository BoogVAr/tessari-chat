//! Engine adapters: remote OpenAI-compatible clients and managed sidecars.

mod echo;
mod llamacpp;
mod mlx;
mod openai;
mod registry;
mod sse;

pub use echo::EchoEngine;
pub use llamacpp::LlamaCppEngine;
pub use mlx::MlxEngine;
pub use openai::OpenAiCompatibleEngine;
pub use registry::EngineRegistry;

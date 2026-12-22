//! Engine boundary: pluggable inference backends.

mod capabilities;
mod engine;
mod events;
mod request;

pub use capabilities::{DrafterSpec, EngineCapabilities, PerformanceMode};
pub use engine::Engine;
pub use events::EngineEvent;
pub use request::ChatRequest;

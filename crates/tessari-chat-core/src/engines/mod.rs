//! Engine boundary: pluggable inference backends.

mod engine;
mod events;
mod request;

pub use engine::Engine;
pub use events::EngineEvent;
pub use request::ChatRequest;

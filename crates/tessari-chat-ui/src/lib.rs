//! tessari-chat UI: GPUI views over the typed application state.

mod error;
pub mod theme;
pub mod views;

mod app;

pub use app::{AppState, Message};
pub use error::{Error, Result};

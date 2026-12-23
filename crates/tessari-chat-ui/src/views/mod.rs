//! Window views: sidebar rail, conversation surface, models, composer-first empty state.

mod chat_tree;
mod models;
mod monitor;
mod root;
mod search;
mod sidebar;
mod skills_view;
mod stats;

pub use models::{LoadPreset, ModelListItem};
pub use root::{ChatStore, DownloadEvent, RootView, StreamEvent};

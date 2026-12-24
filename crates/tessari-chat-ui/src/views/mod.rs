//! Window views: sidebar rail, conversation surface, models, composer-first empty state.

mod chat_tree;
mod engines;
mod models;
mod monitor;
mod root;
mod search;
mod settings;
mod sidebar;
mod skills_view;
mod stats;
mod tool_blocks_view;
mod widgets;

pub use models::{Accelerators, LoadPreset, ModelListItem};
pub use root::{ChatStore, DownloadEvent, RootView, StreamEvent};
pub use widgets::{icon_lead, icon_trail};

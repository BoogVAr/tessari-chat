//! tessari-chat UI: GPUI views over the typed application state.

mod error;
pub mod theme;
pub mod views;

mod app;

pub use app::{
    ActiveDownload, AppState, CatalogFileInfo, ComposerEffort, ComposerMode, DeleteSubject,
    EngineItem, Message, ModelLoadSettings, ModelSearchItem, RenameSubject, SkillItem, SkillsTab,
    TaskItem,
};
pub use error::{Error, Result};

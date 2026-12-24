//! tessari-chat UI: GPUI views over the typed application state.

mod error;
pub mod theme;
pub mod views;

mod app;
pub mod app_settings;
pub mod commands;
pub mod model_tabs;
pub mod tool_blocks;
pub mod tool_diff;
pub mod tool_icons;
pub mod user_questions;

pub use app::{
    ActiveDownload, AppState, CatalogFileInfo, ComposerEffort, ComposerMode, DeleteSubject,
    EngineItem, Message, ModelLoadSettings, ModelSearchItem, RenameSubject, SkillItem, SkillsTab,
    TaskItem,
};
pub use app_settings::{AppSettings, ComposerDefaults, ContextFillAction, ContextSettings};
pub use error::{Error, Result};
pub use user_questions::{
    UserQuestionAnswer, UserQuestionCard, UserQuestionItem, UserQuestionOption, UserQuestionPrompt,
};

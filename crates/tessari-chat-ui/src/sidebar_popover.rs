//! Pure content builder for the adjacent sidebar chat hover popover.

use std::time::SystemTime;

use tessari_chat_core::chats::{Chat, ChatProject};

use crate::sidebar_marquee::relative_age_label;

/// Generous bounded maximum popover width in pixels so ordinary titles fit on one line.
pub const POPOVER_MAX_WIDTH_PX: f32 = 420.0;
/// Horizontal gap in pixels between the row right edge and popover left edge.
pub const POPOVER_GAP_PX: f32 = 8.0;

/// Content for the adjacent chat popover: one-line title and two context lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatPopoverContent {
    /// Single-line chat title string (never contains newline characters).
    pub title: String,
    /// Context lines (project name or fallback, and working directory or last-updated label).
    pub context_lines: Vec<String>,
}

fn single_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// Builds popover content from real `Chat` and `ChatProject` fields only.
pub fn popover_content(
    chat: &Chat,
    projects: &[ChatProject],
    now: SystemTime,
) -> ChatPopoverContent {
    let normalized_title = single_line(chat.title());
    let title = if normalized_title.is_empty() {
        "Untitled chat".to_string()
    } else {
        normalized_title
    };
    let project_line = chat
        .project_id()
        .and_then(|pid| projects.iter().find(|p| p.id() == pid))
        .map(|p| single_line(p.name()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Ungrouped chat".to_string());
    let dir_or_time = chat
        .working_dir()
        .map(single_line)
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| {
            format!(
                "Last updated: {}",
                relative_age_label(now, chat.updated_at())
            )
        });
    ChatPopoverContent {
        title,
        context_lines: vec![project_line, dir_or_time],
    }
}

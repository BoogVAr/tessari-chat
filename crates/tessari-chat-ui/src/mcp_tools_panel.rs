//! Pure state and messages for the per-server MCP tools toggle panel (no GPUI deps).

use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpToolPanelMsg {
    Opened(String),
    Busy(bool),
    Loaded {
        server_id: String,
        tools: Vec<String>,
        disabled: BTreeSet<String>,
    },
    DisabledUpdated {
        server_id: String,
        disabled: BTreeSet<String>,
    },
    Failed(String),
    Closed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpToolPanelState {
    pub open_for: Option<String>,
    pub loading: bool,
    pub tools: Vec<String>,
    pub disabled: BTreeSet<String>,
    pub error: Option<String>,
}

impl McpToolPanelState {
    pub fn apply(&mut self, msg: McpToolPanelMsg) {
        match msg {
            McpToolPanelMsg::Opened(server_id) => {
                self.open_for = Some(server_id);
                self.loading = true;
                self.tools.clear();
                self.disabled.clear();
                self.error = None;
            }
            McpToolPanelMsg::Busy(b) => self.loading = b,
            McpToolPanelMsg::Loaded {
                server_id,
                tools,
                disabled,
            } => {
                if self.open_for.as_deref() == Some(server_id.as_str()) {
                    self.tools = tools;
                    self.disabled = disabled;
                    self.loading = false;
                    self.error = None;
                }
            }
            McpToolPanelMsg::DisabledUpdated {
                server_id,
                disabled,
            } => {
                if self.open_for.as_deref() == Some(server_id.as_str()) {
                    self.disabled = disabled;
                    self.loading = false;
                    self.error = None;
                }
            }
            McpToolPanelMsg::Failed(e) => {
                self.loading = false;
                self.error = Some(e);
            }
            McpToolPanelMsg::Closed => {
                self.open_for = None;
                self.loading = false;
                self.tools.clear();
                self.disabled.clear();
                self.error = None;
            }
        }
    }

    pub fn enabled_count(&self) -> usize {
        self.tools
            .iter()
            .filter(|t| !self.disabled.contains(*t))
            .count()
    }

    pub fn is_tool_enabled(&self, tool: &str) -> bool {
        self.tools.iter().any(|t| t == tool) && !self.disabled.contains(tool)
    }

    pub fn summary_text(&self) -> String {
        format!(
            "{} of {} tools enabled",
            self.enabled_count(),
            self.tools.len()
        )
    }
}

//! UI DTOs for tool integration catalog cards and connect/disconnect results.

use crate::server_state::ServerSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationToolDto {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub kind: String,
    pub docs_url: String,
    pub configurable: bool,
    pub requires_model: bool,
    pub min_context: u64,
    pub endpoint_with_prefix: bool,
    pub detected: bool,
    pub connected: bool,
    pub steps: Vec<String>,
    pub guide_snippet: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolConnectOutcome {
    pub connected: bool,
    pub conflict: Option<String>,
    pub message: String,
    pub snapshot: Option<Box<ServerSnapshot>>,
}

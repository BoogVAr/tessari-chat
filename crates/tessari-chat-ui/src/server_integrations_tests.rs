//! RED tests for integration catalog filtering, modal routing and context warnings.

use crate::app::{AppState, Message};
use crate::server_integrations_state::IntegrationToolDto;

fn dto(id: &str, name: &str, configurable: bool, min_context: u64) -> IntegrationToolDto {
    IntegrationToolDto {
        id: id.to_string(),
        name: name.to_string(),
        tagline: format!("{name} tagline"),
        kind: "coding".to_string(),
        docs_url: "https://example.test/docs".to_string(),
        configurable,
        requires_model: configurable,
        min_context,
        endpoint_with_prefix: true,
        detected: false,
        connected: false,
        steps: vec!["Step 1".to_string()],
        guide_snippet: "base_url = http://127.0.0.1/v1".to_string(),
    }
}

#[test]
fn integrations_filter_modal_routing_and_context_warning() {
    let mut s = crate::server_state::ServerPageState {
        integrations: vec![
            dto("claude-code", "Claude Code", true, 32768),
            dto("codex", "Codex CLI", true, 32768),
            dto("goose", "Goose", false, 32768),
            dto("hermes", "Hermes Agent", false, 65536),
        ],
        ..Default::default()
    };
    assert_eq!(s.filtered_integrations().len(), 4);
    s.tool_query = "claude".to_string();
    assert_eq!(
        s.filtered_integrations()
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        vec!["claude-code"]
    );
    s.tool_query = "GOOSE".to_string();
    assert_eq!(
        s.filtered_integrations().len(),
        1,
        "case-insensitive tool search on name/tagline"
    );

    s.tool_query.clear();
    s.open_tool_card("claude-code");
    assert_eq!(s.review_tool_id.as_deref(), Some("claude-code"));
    assert!(s.guide_tool_id.is_none());
    assert!(s.review_conflict.is_none());

    s.open_tool_card("goose");
    assert_eq!(s.guide_tool_id.as_deref(), Some("goose"));
    assert!(s.review_tool_id.is_none());

    assert!(
        !s.context_warning(32768),
        "unknown context window does not block/warn as false numeric"
    );
    s.snapshot.context_window = Some(16384);
    assert!(s.context_warning(32768));
    assert!(!s.context_warning(8192));

    let mut st = AppState::default();
    st.update(Message::ServerIntegrationsLoaded(vec![dto(
        "claude-code",
        "Claude Code",
        true,
        32768,
    )]));
    st.update(Message::ServerToolCardClicked("claude-code".to_string()));
    assert_eq!(st.server.review_tool_id.as_deref(), Some("claude-code"));
    st.update(Message::ServerReviewConflict(Some(
        "foreign endpoint".to_string(),
    )));
    assert_eq!(
        st.server.review_conflict.as_deref(),
        Some("foreign endpoint")
    );
    st.update(Message::ServerCloseToolModals);
    assert!(st.server.review_tool_id.is_none() && st.server.review_conflict.is_none());
}

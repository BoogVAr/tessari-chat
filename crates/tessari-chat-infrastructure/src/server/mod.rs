//! In-process local model API server (OpenAI + Anthropic + Responses compatibility).

mod anthropic;
mod anthropic_sse;
mod chat_bridge;
mod claude_connect;
mod codex_connect;
mod config;
mod error;
mod http;
mod http_chat;
mod http_guards;
mod integrations;
mod integrations_backup;
mod manager;
mod model_provider;
mod openai;
mod responses;
mod responses_sse;
mod snippets;
mod telemetry;

#[cfg(test)]
mod tests_curl;
#[cfg(test)]
mod tests_http;
#[cfg(test)]
mod tests_http_sec;
#[cfg(test)]
mod tests_http_tools;
#[cfg(test)]
mod tests_integrations_claude;
#[cfg(test)]
mod tests_integrations_codex;
#[cfg(test)]
mod tests_pure;
#[cfg(test)]
mod tests_pure2;

pub use anthropic::ParsedAnthropicRequest;
pub use anthropic::{
    build_anthropic_message, parse_anthropic_count_tokens, parse_anthropic_messages,
};
pub use anthropic_sse::AnthropicSseState;
pub use chat_bridge::{collect_engine_stream, CollectedReply};
pub use claude_connect::{
    claude_config_dir, claude_connect, claude_disconnect, claude_is_connected,
};
pub use codex_connect::{
    codex_connect, codex_disconnect, codex_home, codex_is_connected, render_profile,
};
pub use config::{is_allowed_cors_origin, is_valid_host_header, ServerSettings};
pub use error::{ServerError, ServerResult};
pub use http::RunningServer;
pub use integrations::{
    build_catalog, detect_bin_in_dirs, detect_bin_on_system, is_configurable_tool, min_context_for,
    CatalogContext, IntegrationInfo,
};
pub use manager::{ServerManager, ServerStatusInfo};
pub use model_provider::{LoadedModel, ModelProvider};
pub use openai::{build_openai_completion, parse_openai_chat, OpenAiSseState, ParsedChatRequest};
pub use responses::{build_responses_object, parse_responses_request};
pub use responses_sse::ResponsesSseState;
pub use snippets::{curl_anthropic, curl_chat_completions, curl_responses};
pub use telemetry::{
    ActivityStats, RequestFilter, RequestRecord, RequestStatus, RequestTelemetry, TelemetryGuard,
};

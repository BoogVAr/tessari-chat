//! Typed server error taxonomy and OpenAI/Anthropic error envelopes.

use serde::Serialize;
use thiserror::Error;

pub type ServerResult<T> = std::result::Result<T, ServerError>;

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("validation error: {0}")]
    Validation(String),
    #[error("payload too large")]
    PayloadTooLarge,
    #[error("unsupported media type")]
    UnsupportedMediaType,
    #[error("unauthorized")]
    Unauthorized,
    #[error("host not allowed")]
    ForbiddenHost,
    #[error("not found")]
    NotFound,
    #[error("method not allowed")]
    MethodNotAllowed,
    #[error("rate limited")]
    RateLimited,
    #[error("server busy")]
    ServerBusy,
    #[error("model not loaded")]
    ModelNotLoaded,
    #[error("upstream error: {0}")]
    Upstream(String),
    #[error("request timed out")]
    Timeout,
    #[error("bind failed: {0}")]
    Bind(String),
    #[error("integration error: {0}")]
    Integration(String),
    #[error("config conflict: {0}")]
    Conflict(String),
}

#[derive(Serialize)]
struct OpenAiErrorEnvelope<'a> {
    error: OpenAiErrorBody<'a>,
}

#[derive(Serialize)]
struct OpenAiErrorBody<'a> {
    message: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    code: &'static str,
}

#[derive(Serialize)]
struct AnthropicErrorEnvelope<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    error: AnthropicErrorBody<'a>,
}

#[derive(Serialize)]
struct AnthropicErrorBody<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    message: &'a str,
}

impl ServerError {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::Validation(_) => 400,
            Self::Unauthorized => 401,
            Self::ForbiddenHost => 403,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::Conflict(_) => 409,
            Self::PayloadTooLarge => 413,
            Self::UnsupportedMediaType => 415,
            Self::RateLimited => 429,
            Self::ServerBusy | Self::ModelNotLoaded | Self::Bind(_) => 503,
            Self::Upstream(_) => 502,
            Self::Timeout => 504,
            Self::Integration(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Validation(_) => "invalid_request",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::Unauthorized => "unauthorized",
            Self::ForbiddenHost => "forbidden_host",
            Self::NotFound => "not_found",
            Self::MethodNotAllowed => "method_not_allowed",
            Self::Conflict(_) => "conflict",
            Self::RateLimited => "rate_limit_exceeded",
            Self::ServerBusy => "server_busy",
            Self::ModelNotLoaded => "model_not_loaded",
            Self::Upstream(_) => "upstream_error",
            Self::Timeout => "request_timeout",
            Self::Bind(_) => "bind_failed",
            Self::Integration(_) => "integration_error",
        }
    }

    pub fn openai_type(&self) -> &'static str {
        match self {
            Self::Unauthorized => "authentication_error",
            Self::RateLimited => "rate_limit_error",
            Self::Validation(_)
            | Self::PayloadTooLarge
            | Self::UnsupportedMediaType
            | Self::ForbiddenHost
            | Self::NotFound
            | Self::MethodNotAllowed
            | Self::Conflict(_) => "invalid_request_error",
            _ => "server_error",
        }
    }

    pub fn anthropic_type(&self) -> &'static str {
        match self {
            Self::Validation(_) | Self::NotFound | Self::MethodNotAllowed | Self::Conflict(_) => {
                "invalid_request_error"
            }
            Self::Unauthorized => "authentication_error",
            Self::ForbiddenHost => "permission_error",
            Self::RateLimited => "rate_limit_error",
            Self::PayloadTooLarge | Self::UnsupportedMediaType => "invalid_request_error",
            Self::ModelNotLoaded | Self::ServerBusy => "overloaded_error",
            Self::Timeout => "timeout_error",
            _ => "api_error",
        }
    }

    pub fn safe_message(&self) -> String {
        match self {
            Self::Validation(m) | Self::Conflict(m) | Self::Integration(m) => m.clone(),
            Self::Upstream(_) => "upstream model engine error".to_string(),
            Self::Bind(_) => "server listener could not bind".to_string(),
            other => other.to_string(),
        }
    }

    pub fn body_bytes(&self, anthropic: bool) -> Vec<u8> {
        let message = self.safe_message();
        if anthropic {
            let env = AnthropicErrorEnvelope {
                kind: "error",
                error: AnthropicErrorBody {
                    kind: self.anthropic_type(),
                    message: &message,
                },
            };
            serde_json::to_vec(&env).unwrap_or_else(|_| b"{\"type\":\"error\"}".to_vec())
        } else {
            let env = OpenAiErrorEnvelope {
                error: OpenAiErrorBody {
                    message: &message,
                    kind: self.openai_type(),
                    code: self.code(),
                },
            };
            serde_json::to_vec(&env).unwrap_or_else(|_| b"{\"error\":{}}".to_vec())
        }
    }
}

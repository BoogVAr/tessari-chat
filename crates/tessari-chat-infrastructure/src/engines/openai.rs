//! OpenAI-compatible remote engine (strata, atomic-chat, ollama, LM Studio, llama-server).

use std::time::Duration;

use futures::stream::{self, BoxStream};
use futures::StreamExt;
use serde::Serialize;
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_core::Result as CoreResult;
use tessari_chat_types::EngineId;

use super::sse::SseParser;

/// Default timeout for a streamed completion.
const STREAM_TIMEOUT: Duration = Duration::from_secs(300);

/// An engine speaking the OpenAI chat-completions protocol over HTTP(S).
pub struct OpenAiCompatibleEngine {
    id: EngineId,
    client: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    default_model: String,
}

impl OpenAiCompatibleEngine {
    /// Builds an engine against a base URL like `http://localhost:1337/v1`.
    pub fn new(
        id: EngineId,
        base_url: impl Into<String>,
        default_model: impl Into<String>,
    ) -> CoreResult<Self> {
        Self::with_api_key(id, base_url, default_model, None)
    }

    /// Builds an engine with an optional bearer token.
    pub fn with_api_key(
        id: EngineId,
        base_url: impl Into<String>,
        default_model: impl Into<String>,
        api_key: Option<String>,
    ) -> CoreResult<Self> {
        let base_url = base_url.into();
        if base_url.trim().is_empty() {
            return Err(tessari_chat_core::Error::Validation(
                "engine base url is empty",
            ));
        }
        let default_model = default_model.into();
        if default_model.trim().is_empty() {
            return Err(tessari_chat_core::Error::Validation(
                "engine default model is empty",
            ));
        }
        let client = reqwest::Client::builder()
            .timeout(STREAM_TIMEOUT)
            .build()
            .map_err(|error| tessari_chat_core::Error::Engine(error.to_string()))?;
        Ok(Self {
            id,
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            default_model,
        })
    }

    /// Engine identifier.
    pub fn id(&self) -> &EngineId {
        &self.id
    }
}

#[derive(Serialize)]
struct ApiRequest<'a> {
    model: &'a str,
    messages: Vec<ApiMessage<'a>>,
    stream: bool,
}

#[derive(Serialize)]
struct ApiMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(serde::Deserialize)]
struct ApiChunk {
    choices: Vec<ApiChoice>,
    usage: Option<ApiUsage>,
}

#[derive(serde::Deserialize)]
struct ApiChoice {
    delta: Option<ApiDelta>,
}

#[derive(serde::Deserialize)]
struct ApiDelta {
    content: Option<String>,
}

#[derive(serde::Deserialize)]
struct ApiUsage {
    prompt_tokens: u64,
    completion_tokens: u64,
}

impl Engine for OpenAiCompatibleEngine {
    fn stream_chat(&self, request: ChatRequest) -> BoxStream<'_, CoreResult<EngineEvent>> {
        let model = if request.model.trim().is_empty() {
            self.default_model.clone()
        } else {
            request.model.clone()
        };
        let messages = request
            .messages
            .iter()
            .map(|message| ApiMessage {
                role: message.role().as_str(),
                content: message.content(),
            })
            .collect();
        let body = ApiRequest {
            model: &model,
            messages,
            stream: true,
        };
        let url = format!("{}/chat/completions", self.base_url);
        let mut builder = self.client.post(&url).json(&body);
        if let Some(api_key) = &self.api_key {
            builder = builder.bearer_auth(api_key);
        }

        let id = self.id.clone();
        Box::pin(
            stream::once(async move {
                let events: Vec<CoreResult<EngineEvent>> = match builder
                    .send()
                    .await
                    .and_then(|response| response.error_for_status())
                {
                    Err(error) => vec![Err(tessari_chat_core::Error::Engine(error.to_string()))],
                    Ok(response) => {
                        let bytes = response
                            .bytes_stream()
                            .map(|chunk| chunk.map_err(|error| error.to_string()));
                        futures::pin_mut!(bytes);
                        let mut parser = SseParser::new();
                        let mut output: Vec<CoreResult<EngineEvent>> = Vec::new();
                        while let Some(chunk) = bytes.next().await {
                            match chunk {
                                Ok(chunk) => {
                                    for event in parser.feed(&chunk) {
                                        push_event(&id, &mut output, event.data.as_str());
                                    }
                                }
                                Err(error) => {
                                    output.push(Err(tessari_chat_core::Error::Engine(error)));
                                    break;
                                }
                            }
                        }
                        for event in parser.finish() {
                            push_event(&id, &mut output, event.data.as_str());
                        }
                        if !output
                            .last()
                            .is_some_and(|last| matches!(last, Ok(EngineEvent::Done)))
                        {
                            output.push(Ok(EngineEvent::Done));
                        }
                        output
                    }
                };
                events
            })
            .map(stream::iter)
            .flatten(),
        )
    }
}

fn push_event(_id: &EngineId, output: &mut Vec<CoreResult<EngineEvent>>, data: &str) {
    if data.trim() == "[DONE]" {
        output.push(Ok(EngineEvent::Done));
        return;
    }
    match serde_json::from_str::<ApiChunk>(data) {
        Ok(chunk) => {
            if let Some(usage) = chunk.usage {
                output.push(Ok(EngineEvent::Usage {
                    prompt_tokens: usage.prompt_tokens,
                    completion_tokens: usage.completion_tokens,
                }));
            }
            for choice in chunk.choices {
                if let Some(delta) = choice.delta {
                    if let Some(content) = delta.content {
                        if !content.is_empty() {
                            output.push(Ok(EngineEvent::Token { delta: content }));
                        }
                    }
                }
            }
        }
        Err(error) => output.push(Err(tessari_chat_core::Error::Engine(format!(
            "malformed chunk: {error}"
        )))),
    }
}

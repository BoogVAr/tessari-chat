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
    context_window: Option<u64>,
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
            context_window: None,
        })
    }

    /// Declares the model's context window (tokens) for the UI capacity bar.
    pub fn with_context_window(mut self, tokens: u64) -> Self {
        self.context_window = Some(tokens);
        self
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
        // The SSE body is parsed incrementally: every parsed event is yielded
        // as it arrives (buffering the whole body here would defeat live
        // token streaming upstream).
        enum SseState {
            Start,
            Reading {
                bytes: std::pin::Pin<
                    Box<dyn futures::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send>,
                >,
                parser: SseParser,
                pending: std::collections::VecDeque<CoreResult<EngineEvent>>,
                done_reading: bool,
            },
            Failed,
        }

        Box::pin(
            stream::unfold((SseState::Start, Some(builder)), move |(state, builder)| {
                let id = id.clone();
                async move {
                    match state {
                        SseState::Start => {
                            let builder = builder.expect("start state carries the request");
                            match builder.send().await {
                                Ok(response) => match response.error_for_status() {
                                    Ok(response) => Some((
                                        None,
                                        (
                                            SseState::Reading {
                                                bytes: Box::pin(response.bytes_stream()),
                                                parser: SseParser::new(),
                                                pending: std::collections::VecDeque::new(),
                                                done_reading: false,
                                            },
                                            None,
                                        ),
                                    )),
                                    Err(error) => Some((
                                        Some(Err(tessari_chat_core::Error::Engine(
                                            error.to_string(),
                                        ))),
                                        (SseState::Failed, None),
                                    )),
                                },
                                Err(error) => Some((
                                    Some(Err(tessari_chat_core::Error::Engine(error.to_string()))),
                                    (SseState::Failed, None),
                                )),
                            }
                        }
                        SseState::Reading {
                            mut bytes,
                            mut parser,
                            mut pending,
                            mut done_reading,
                        } => {
                            while pending.is_empty() {
                                if done_reading {
                                    return None;
                                }
                                match bytes.next().await {
                                    Some(Ok(chunk)) => {
                                        for event in parser.feed(&chunk) {
                                            push_event(&id, &mut pending, event.data.as_str());
                                        }
                                    }
                                    Some(Err(error)) => {
                                        return Some((
                                            Some(Err(tessari_chat_core::Error::Engine(
                                                error.to_string(),
                                            ))),
                                            (SseState::Failed, None),
                                        ));
                                    }
                                    None => {
                                        done_reading = true;
                                        for event in parser.finish() {
                                            push_event(&id, &mut pending, event.data.as_str());
                                        }
                                        let saw_done = pending
                                            .iter()
                                            .any(|event| matches!(event, Ok(EngineEvent::Done)));
                                        if !saw_done {
                                            pending.push_back(Ok(EngineEvent::Done));
                                        }
                                    }
                                }
                            }
                            let event = pending.pop_front();
                            Some((
                                event,
                                (
                                    SseState::Reading {
                                        bytes,
                                        parser,
                                        pending,
                                        done_reading,
                                    },
                                    None,
                                ),
                            ))
                        }
                        SseState::Failed => None,
                    }
                }
            })
            .filter_map(|item| async move { item }),
        )
    }
    fn context_window(&self) -> Option<u64> {
        self.context_window
    }
}

fn push_event(
    _id: &EngineId,
    output: &mut std::collections::VecDeque<CoreResult<EngineEvent>>,
    data: &str,
) {
    if data.trim() == "[DONE]" {
        output.push_back(Ok(EngineEvent::Done));
        return;
    }
    match serde_json::from_str::<ApiChunk>(data) {
        Ok(chunk) => {
            if let Some(usage) = chunk.usage {
                output.push_back(Ok(EngineEvent::Usage {
                    prompt_tokens: usage.prompt_tokens,
                    completion_tokens: usage.completion_tokens,
                }));
            }
            for choice in chunk.choices {
                if let Some(delta) = choice.delta {
                    if let Some(content) = delta.content {
                        if !content.is_empty() {
                            output.push_back(Ok(EngineEvent::Token { delta: content }));
                        }
                    }
                }
            }
        }
        Err(error) => output.push_back(Err(tessari_chat_core::Error::Engine(format!(
            "malformed chunk: {error}"
        )))),
    }
}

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
    /// llama-server does not send usage in streaming chunks without this
    /// (the 0-token stats); OpenAI-compatible servers ignore it safely.
    stream_options: StreamOptions,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ApiTool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct ApiTool<'a> {
    #[serde(rename = "type")]
    tool_type: &'a str,
    function: ApiToolFunction<'a>,
}

#[derive(Serialize)]
struct ApiToolFunction<'a> {
    name: &'a str,
    description: &'a str,
    parameters: serde_json::Value,
}

/// One recorded tool call from the persisted assistant turn (`⚒ {json}`).
/// Owned strings: the arguments carry escaped quotes, which serde must
/// unescape into fresh allocations — borrowed deserialization refuses them.
#[derive(serde::Deserialize)]
struct RecordedCall {
    name: String,
    arguments: String,
}

/// Parses the persisted tool-result header: `[tool name target] output`.
fn parse_tool_result(content: &str) -> Option<(&str, &str)> {
    let rest = content.strip_prefix("[tool ")?;
    let (_, output) = rest.split_once("] ")?;
    Some((rest, output))
}

/// Builds the wire messages. Tool turns use the standard OpenAI agentic
/// shape (the way Strata's serve layer talks to the engine): an assistant
/// message carries `tool_calls`, and each result rides back as a role
/// "tool" message bound by `tool_call_id` — NOT as a system blob that the
/// old folding pushed to the top of the prompt, where the model could not
/// connect the file content to its own read_file call (the loop the user
/// kept hitting). Remaining system messages fold into ONE leading block
/// (templates raise_exception on mid-conversation system messages).
fn fold_system_messages(messages: &[tessari_chat_core::chats::ChatMessage]) -> Vec<ApiMessage<'_>> {
    let mut system_parts: Vec<&str> = Vec::new();
    let mut api_messages: Vec<ApiMessage<'_>> = Vec::new();
    let mut index = 0;
    while index < messages.len() {
        let message = &messages[index];
        // Assistant tool-call turn in the machine format?
        if message.role() == tessari_chat_core::chats::Role::Assistant {
            if let Some(json) = message.content().strip_prefix("\u{2692} ") {
                if let Ok(calls) = serde_json::from_str::<Vec<RecordedCall>>(json) {
                    let ids = (0..calls.len())
                        .map(|at| format!("call_{index}_{at}"))
                        .collect::<Vec<_>>();
                    api_messages.push(ApiMessage {
                        role: "assistant",
                        content: None,
                        tool_call_id: None,
                        tool_calls: Some(
                            calls
                                .iter()
                                .zip(ids.iter())
                                .map(|(call, id)| ApiSentCall {
                                    id: id.clone(),
                                    kind: "function",
                                    function: ApiSentFunction {
                                        name: call.name.clone(),
                                        arguments: call.arguments.clone(),
                                    },
                                })
                                .collect(),
                        ),
                    });
                    index += 1;
                    // Bind the following tool results to their calls, in order.
                    for id in &ids {
                        let Some(next) = messages.get(index) else {
                            break;
                        };
                        if next.role() != tessari_chat_core::chats::Role::System {
                            break;
                        }
                        let Some((_, output)) = parse_tool_result(next.content()) else {
                            break;
                        };
                        api_messages.push(ApiMessage {
                            role: "tool",
                            content: Some(std::borrow::Cow::Borrowed(output)),
                            tool_call_id: Some(id.clone()),
                            tool_calls: None,
                        });
                        index += 1;
                    }
                    continue;
                }
            }
        }
        if message.role() == tessari_chat_core::chats::Role::System {
            // Tool results bound to a machine turn were consumed above (the
            // assistant branch advanced the index past them); anything left
            // here — plain notes, or old-history results in the display
            // format without a machine turn — folds into the leading block.
            system_parts.push(message.content());
            index += 1;
            continue;
        }
        api_messages.push(ApiMessage {
            role: message.role().as_str(),
            content: Some(std::borrow::Cow::Borrowed(message.content())),
            tool_call_id: None,
            tool_calls: None,
        });
        index += 1;
    }
    if !system_parts.is_empty() {
        api_messages.insert(
            0,
            ApiMessage {
                role: "system",
                content: Some(std::borrow::Cow::Owned(system_parts.join("\n\n"))),
                tool_call_id: None,
                tool_calls: None,
            },
        );
    }
    api_messages
}

#[derive(Serialize)]
struct ApiSentFunction {
    name: String,
    arguments: String,
}

#[derive(Serialize)]
struct ApiSentCall {
    id: String,
    #[serde(rename = "type")]
    kind: &'static str,
    function: ApiSentFunction,
}

#[derive(Serialize)]
struct ApiMessage<'a> {
    role: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<std::borrow::Cow<'a, str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<ApiSentCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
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
    /// DeepSeek-style reasoning field used by OpenAI-compatible servers.
    reasoning_content: Option<String>,
    /// OpenAI-style reasoning field (o-series and pass-through servers).
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ApiToolCallFragment>,
}

#[derive(serde::Deserialize)]
struct ApiToolCallFragment {
    index: Option<u64>,
    id: Option<String>,
    #[serde(rename = "function")]
    function: Option<ApiToolCallFunction>,
}

#[derive(serde::Deserialize)]
struct ApiToolCallFunction {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(serde::Deserialize)]
struct ApiUsage {
    prompt_tokens: u64,
    completion_tokens: u64,
    /// OpenAI/DeepSeek breakdown: reasoning tokens inside the completion
    /// count (reported by llama.cpp b13640+ and Strata's serve layer).
    completion_tokens_details: Option<ApiCompletionDetails>,
}

#[derive(serde::Deserialize)]
struct ApiCompletionDetails {
    reasoning_tokens: Option<u64>,
}

impl Engine for OpenAiCompatibleEngine {
    fn stream_chat(&self, request: ChatRequest) -> BoxStream<'_, CoreResult<EngineEvent>> {
        let model = if request.model.trim().is_empty() {
            self.default_model.clone()
        } else {
            request.model.clone()
        };
        let api_messages = fold_system_messages(&request.messages);
        let tools: Vec<ApiTool<'_>> = request
            .tools
            .iter()
            .map(|tool| ApiTool {
                tool_type: "function",
                function: ApiToolFunction {
                    name: &tool.name,
                    description: &tool.description,
                    parameters: serde_json::from_str(&tool.parameters_json)
                        .unwrap_or_else(|_| serde_json::json!({"type": "object"})),
                },
            })
            .collect();
        let body = ApiRequest {
            model: &model,
            messages: api_messages,
            stream: true,
            stream_options: StreamOptions {
                include_usage: true,
            },
            tools,
            reasoning_effort: request.effort.map(|effort| effort.as_str()),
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
                /// Tool-call fragments keyed by stream index, buffered until Done.
                tool_calls: std::collections::BTreeMap<u64, BufferedToolCall>,
                /// What the stream actually produced — an HTTP 200 with an
                /// empty body must not pass for a finished reply (the chat
                /// "just stops" otherwise; user log 2026-12-23 showed
                /// `reply finished: last prompt 0 tokens` with no error).
                saw_output: bool,
                /// Raw body head (first ~2 KiB), attached to the empty-stream
                /// error so the next occurrence carries ground truth instead
                /// of a guess.
                raw_head: String,
                /// Whether "[DONE]" was already emitted ([DONE] usually ends
                /// the body, so the end-of-body synthesis must not repeat it).
                done_emitted: bool,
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
                                Ok(response) => {
                                    let status = response.status();
                                    if !status.is_success() {
                                        // Surface the server's error body —
                                        // a bare "HTTP 400" hides the cause.
                                        let body = response.text().await.unwrap_or_default();
                                        return Some((
                                            Some(Err(tessari_chat_core::Error::Engine(format!(
                                                "{status}: {body}"
                                            )))),
                                            (SseState::Failed, None),
                                        ));
                                    }
                                    Some((
                                        None,
                                        (
                                            SseState::Reading {
                                                bytes: Box::pin(response.bytes_stream()),
                                                parser: SseParser::new(),
                                                pending: std::collections::VecDeque::new(),
                                                done_reading: false,
                                                tool_calls: std::collections::BTreeMap::new(),
                                                saw_output: false,
                                                raw_head: String::new(),
                                                done_emitted: false,
                                            },
                                            None,
                                        ),
                                    ))
                                }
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
                            mut tool_calls,
                            mut saw_output,
                            mut raw_head,
                            mut done_emitted,
                        } => {
                            while pending.is_empty() {
                                if done_reading {
                                    return None;
                                }
                                match bytes.next().await {
                                    Some(Ok(chunk)) => {
                                        if raw_head.len() < 2048 {
                                            raw_head.push_str(&String::from_utf8_lossy(&chunk));
                                            raw_head.truncate(2048);
                                        }
                                        for event in parser.feed(&chunk) {
                                            let outcome = push_event(
                                                &id,
                                                &mut pending,
                                                &mut tool_calls,
                                                event.data.as_str(),
                                            );
                                            saw_output |= outcome.output;
                                            done_emitted |= outcome.done;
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
                                            let outcome = push_event(
                                                &id,
                                                &mut pending,
                                                &mut tool_calls,
                                                event.data.as_str(),
                                            );
                                            saw_output |= outcome.output;
                                            done_emitted |= outcome.done;
                                        }
                                        // Buffered tool calls MUST surface
                                        // before Done: the round ends at Done,
                                        // and servers send [DONE] right after
                                        // the last fragment — a Done-first
                                        // order dropped every tool call into
                                        // an empty reply (the 2026-12-23 bug:
                                        // "Отчисти рабочую папку" → nothing).
                                        pending.retain(|event| {
                                            !matches!(event, Ok(EngineEvent::Done))
                                        });
                                        flush_tool_calls(&mut pending, &mut tool_calls);
                                        if !saw_output && tool_calls.is_empty() {
                                            // HTTP 200, body ended, nothing
                                            // emitted: surface it with the raw
                                            // body head so the cause is
                                            // visible instead of guessed.
                                            let head = if raw_head.trim().is_empty() {
                                                "(body empty)".to_string()
                                            } else {
                                                format!("raw body head: {}", raw_head.trim())
                                            };
                                            pending.push_back(Err(
                                                tessari_chat_core::Error::Engine(
                                                    format!(
                                                        "engine returned an empty stream (HTTP 200, no content, no usage) — the server accepted the request but produced nothing; {head}"
                                                    ),
                                                ),
                                            ));
                                        }
                                        // Exactly one Done, at the very end.
                                        if !done_emitted {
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
                                        tool_calls,
                                        saw_output,
                                        raw_head,
                                        done_emitted,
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

/// Buffered fragments of one streamed tool call: (id, name, arguments).
type BufferedToolCall = (Option<String>, Option<String>, String);

/// Emits one ToolCall event per buffered index and drains the buffer.
fn flush_tool_calls(
    output: &mut std::collections::VecDeque<CoreResult<EngineEvent>>,
    tool_calls: &mut std::collections::BTreeMap<u64, BufferedToolCall>,
) {
    let indexes = tool_calls.keys().copied().collect::<Vec<_>>();
    for index in indexes {
        let call = tool_calls
            .remove(&index)
            .unwrap_or((None, None, String::new()));
        if let Some(name) = call.1 {
            output.push_back(Ok(EngineEvent::ToolCall {
                id: call.0.unwrap_or_default(),
                name,
                arguments: call.2,
            }));
        }
    }
}

/// What one parsed chunk contributed: `output` marks content (token,
/// reasoning, usage or a tool-call fragment) for the empty-stream check;
/// `done` marks the "[DONE]" sentinel so it is never emitted twice.
struct ChunkOutcome {
    output: bool,
    done: bool,
}

fn push_event(
    _id: &EngineId,
    output: &mut std::collections::VecDeque<CoreResult<EngineEvent>>,
    tool_calls: &mut std::collections::BTreeMap<u64, BufferedToolCall>,
    data: &str,
) -> ChunkOutcome {
    if data.trim() == "[DONE]" {
        // The buffered tool calls surface BEFORE Done: the round ends at
        // Done, and servers send [DONE] in the same read as the last
        // fragment — a Done-first order drops the call (2026-12-23 bug).
        flush_tool_calls(output, tool_calls);
        output.push_back(Ok(EngineEvent::Done));
        return ChunkOutcome {
            output: false,
            done: true,
        };
    }
    let mut saw_output = false;
    match serde_json::from_str::<ApiChunk>(data) {
        Ok(chunk) => {
            if let Some(usage) = chunk.usage {
                saw_output = true;
                output.push_back(Ok(EngineEvent::Usage {
                    prompt_tokens: usage.prompt_tokens,
                    completion_tokens: usage.completion_tokens,
                    reasoning_tokens: usage
                        .completion_tokens_details
                        .and_then(|details| details.reasoning_tokens)
                        .unwrap_or(0),
                }));
            }
            for choice in chunk.choices {
                if let Some(delta) = choice.delta {
                    if let Some(reasoning) = delta
                        .reasoning_content
                        .or(delta.reasoning)
                        .filter(|text| !text.is_empty())
                    {
                        saw_output = true;
                        output.push_back(Ok(EngineEvent::Reasoning { delta: reasoning }));
                    }
                    if let Some(content) = delta.content {
                        if !content.is_empty() {
                            saw_output = true;
                            output.push_back(Ok(EngineEvent::Token { delta: content }));
                        }
                    }
                    for fragment in delta.tool_calls {
                        saw_output = true;
                        let index = fragment.index.unwrap_or(0);
                        let entry = tool_calls
                            .entry(index)
                            .or_insert((None, None, String::new()));
                        if let Some(id) = fragment.id {
                            entry.0 = Some(id);
                        }
                        if let Some(function) = fragment.function {
                            if let Some(name) = function.name {
                                entry.1 = Some(name);
                            }
                            if let Some(arguments) = function.arguments {
                                entry.2.push_str(&arguments);
                            }
                        }
                    }
                }
            }
        }
        Err(error) => output.push_back(Err(tessari_chat_core::Error::Engine(format!(
            "malformed chunk: {error}"
        )))),
    }
    ChunkOutcome {
        output: saw_output,
        done: false,
    }
}

#[cfg(test)]
mod tests {
    use tessari_chat_core::chats::{ChatMessage, Role};
    use tessari_chat_types::ChatId;

    fn make(role: Role, content: &str) -> ChatMessage {
        ChatMessage::new(
            tessari_chat_types::MessageId::new(),
            ChatId::new(),
            role,
            content.to_string(),
            std::time::SystemTime::now(),
        )
        .expect("message")
    }

    #[test]
    fn tool_turns_use_protocol_tool_messages() {
        // The persisted machine turn (⚒ + JSON) becomes an assistant message
        // carrying tool_calls; each following tool result becomes a
        // role:"tool" message bound by tool_call_id — the result stays
        // attached to its call instead of folding into a leading system blob.
        let messages = vec![
            make(Role::User, "read the file"),
            make(
                Role::Assistant,
                "\u{2692} [{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"a.txt\\\"}\"}]",
            ),
            make(Role::System, "[tool read_file a.txt] file body here"),
            make(Role::Assistant, "done"),
        ];
        let folded = fold_system_messages(&messages);
        assert_eq!(folded.len(), 4);
        assert_eq!(folded[0].role, "user");
        let calls = folded[1].tool_calls.as_ref().expect("tool_calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "read_file");
        assert_eq!(calls[0].id, "call_1_0");
        assert!(folded[1].content.is_none());
        assert_eq!(folded[2].role, "tool");
        assert_eq!(folded[2].tool_call_id.as_deref(), Some("call_1_0"));
        assert!(folded[2]
            .content
            .as_ref()
            .expect("tool content")
            .contains("file body here"));
        assert_eq!(folded[3].role, "assistant");
    }

    use super::*;

    #[test]
    fn system_messages_fold_into_one_leading_block() {
        use tessari_chat_core::chats::{ChatMessage, Role};
        use tessari_chat_types::ChatId;
        let chat = ChatId::new();
        let make = |role, text: &str| {
            ChatMessage::new(
                tessari_chat_types::MessageId::new(),
                chat,
                role,
                text.to_string(),
                std::time::SystemTime::now(),
            )
            .expect("message")
        };
        let messages = vec![
            make(Role::User, "hello"),
            make(Role::Assistant, "hi"),
            make(Role::System, "[tool list_files] ok"),
            make(Role::User, "next"),
            make(Role::System, "skills note"),
        ];
        let folded = fold_system_messages(&messages);
        assert_eq!(folded.len(), 4);
        assert_eq!(folded[0].role, "system");
        assert!(folded[0]
            .content
            .as_ref()
            .expect("system content")
            .contains("[tool list_files] ok\n\nskills note"));
        assert_eq!(folded[1].role, "user");
        assert_eq!(folded[2].role, "assistant");
        assert_eq!(folded[3].role, "user");
    }

    #[test]
    fn no_system_messages_means_no_leading_block() {
        use tessari_chat_core::chats::{ChatMessage, Role};
        use tessari_chat_types::ChatId;
        let chat = ChatId::new();
        let make = |role, text: &str| {
            ChatMessage::new(
                tessari_chat_types::MessageId::new(),
                chat,
                role,
                text.to_string(),
                std::time::SystemTime::now(),
            )
            .expect("message")
        };
        let messages = vec![make(Role::User, "a"), make(Role::Assistant, "b")];
        let folded = fold_system_messages(&messages);
        assert_eq!(folded.len(), 2);
        assert!(folded.iter().all(|message| message.role != "system"));
    }

    #[test]
    fn tool_call_fragments_reassemble_across_chunks() {
        // The user's suspicion (2026-12-23): a tool call must survive the
        // fragment stream — id/name in the first chunk, argument pieces in
        // the following ones — and surface as ONE ToolCall event.
        let first = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"run_command","arguments":"{\"command\": \""}}]}}]}"#;
        let second = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"rm -rf x\"}"}}]}}]}"#;
        let mut output = std::collections::VecDeque::new();
        let mut tool_calls = std::collections::BTreeMap::new();
        let saw1 = push_event(&EngineId::new("test"), &mut output, &mut tool_calls, first).output;
        let saw2 = push_event(&EngineId::new("test"), &mut output, &mut tool_calls, second).output;
        assert!(saw1 && saw2, "tool fragments count as output");
        assert_eq!(tool_calls.len(), 1);
        let flushed = tool_calls.remove(&0).expect("one buffered call");
        assert_eq!(flushed.0.as_deref(), Some("call_1"));
        assert_eq!(flushed.1.as_deref(), Some("run_command"));
        assert_eq!(flushed.2, "{\"command\": \"rm -rf x\"}");
        assert!(output.is_empty(), "no event before the stream ends");
    }

    #[test]
    fn done_flushes_buffered_tool_calls_first() {
        // Regression for the 2026-12-23 bug: [DONE] arrives in the same read
        // as the last fragment; the ToolCall event must precede Done.
        let first = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"run_command","arguments":"{}"}}]}}]}"#;
        let mut output = std::collections::VecDeque::new();
        let mut tool_calls = std::collections::BTreeMap::new();
        push_event(&EngineId::new("test"), &mut output, &mut tool_calls, first);
        let outcome = push_event(
            &EngineId::new("test"),
            &mut output,
            &mut tool_calls,
            "[DONE]",
        );
        assert!(outcome.done);
        assert!(tool_calls.is_empty(), "buffer drained at [DONE]");
        match output.pop_front() {
            Some(Ok(EngineEvent::ToolCall { name, .. })) => assert_eq!(name, "run_command"),
            other => panic!("ToolCall must come first: {other:?}"),
        }
        match output.pop_front() {
            Some(Ok(EngineEvent::Done)) => {}
            other => panic!("Done must follow the flush: {other:?}"),
        }
    }

    #[test]
    fn tool_serializes_with_openai_type_key() {
        // Regression: the wire format requires "type":"function"; with the
        // default serde field naming the request carried "tool_type" and
        // the server rejected every chat request that included tools.
        let tool = ApiTool {
            tool_type: "function",
            function: ApiToolFunction {
                name: "list_files",
                description: "Lists files",
                parameters: serde_json::json!({"type": "object"}),
            },
        };
        let json = serde_json::to_value(&tool).expect("tool serializes");
        assert_eq!(json["type"], "function");
        assert_eq!(json["function"]["name"], "list_files");
        assert!(json.get("tool_type").is_none());
    }

    #[test]
    fn reasoning_effort_serializes_only_when_set() {
        let message = ApiMessage {
            role: "user",
            content: Some(std::borrow::Cow::Borrowed("hi")),
            tool_calls: None,
            tool_call_id: None,
        };
        let none = ApiRequest {
            model: "m",
            messages: vec![message],
            stream: true,
            stream_options: StreamOptions {
                include_usage: true,
            },
            tools: Vec::new(),
            reasoning_effort: None,
        };
        let json = serde_json::to_value(&none).expect("request serializes");
        assert!(json.get("reasoning_effort").is_none());

        let some = ApiRequest {
            reasoning_effort: Some("xhigh"),
            ..none
        };
        let json = serde_json::to_value(&some).expect("request serializes");
        assert_eq!(json["reasoning_effort"], "xhigh");
    }

    #[test]
    fn reasoning_fields_parse_into_reasoning_events() {
        // Servers emit either DeepSeek-style "reasoning_content" or an
        // OpenAI-style "reasoning" delta; both must surface as Reasoning.
        for field in ["reasoning_content", "reasoning"] {
            let chunk = format!(r#"{{"choices":[{{"delta":{{"{field}":"let me think"}}}}]}}"#);
            let mut output = std::collections::VecDeque::new();
            let mut tool_calls = std::collections::BTreeMap::new();
            let outcome = push_event(&EngineId::new("test"), &mut output, &mut tool_calls, &chunk);
            assert!(outcome.output, "reasoning delta counts as output");
            match output.pop_front() {
                Some(Ok(EngineEvent::Reasoning { delta })) => {
                    assert_eq!(delta, "let me think");
                }
                other => panic!("unexpected event for {field}: {other:?}"),
            }
        }
    }
}

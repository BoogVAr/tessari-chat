//! Model route handlers: typed parsing, bounded queue, non-stream and streaming SSE.

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use http_body_util::{BodyExt, Limited, StreamBody};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::{HeaderMap, Method, Response, StatusCode};
use serde::Serialize;
use tessari_chat_core::chats::Role;
use tessari_chat_core::engines::EngineEvent;
use tessari_chat_types::ChatId;

use super::anthropic::{
    build_anthropic_message, parse_anthropic_count_tokens, parse_anthropic_messages,
    AnthropicSseState,
};
use super::chat_bridge::{build_chat_request, collect_engine_stream};
use super::error::{ServerError, ServerResult};
use super::http::{http_response, BoxedBody, HttpContext};
use super::openai::{
    build_openai_completion, parse_openai_chat, OpenAiSseState, ParsedChatRequest,
};
use super::responses::{build_responses_object, parse_responses_request, ResponsesSseState};
use super::telemetry::TelemetryGuard;

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn make_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{nanos:x}-{seq:x}")
}

#[derive(Serialize)]
struct ModelList<'a> {
    object: &'static str,
    data: Vec<ModelEntry<'a>>,
}

#[derive(Serialize)]
struct ModelEntry<'a> {
    id: &'a str,
    object: &'static str,
    created: u64,
    owned_by: &'static str,
}

enum SseEncoder {
    OpenAi(OpenAiSseState),
    Anthropic(AnthropicSseState),
    Responses(ResponsesSseState),
}

impl SseEncoder {
    fn start(&mut self) -> Vec<String> {
        match self {
            Self::OpenAi(_) => Vec::new(),
            Self::Anthropic(s) => s.start(),
            Self::Responses(s) => s.start(),
        }
    }
    fn on_event(&mut self, ev: &EngineEvent) -> Vec<String> {
        match self {
            Self::OpenAi(s) => s.on_event(ev),
            Self::Anthropic(s) => s.on_event(ev),
            Self::Responses(s) => s.on_event(ev),
        }
    }
    fn finish(&mut self) -> Vec<String> {
        match self {
            Self::OpenAi(s) => s.finish(),
            Self::Anthropic(s) => s.finish(),
            Self::Responses(s) => s.finish(),
        }
    }
}

enum ParsedProtocol {
    OpenAi(ParsedChatRequest),
    Responses(ParsedChatRequest),
    Anthropic(super::anthropic::ParsedAnthropicRequest),
}

impl ParsedProtocol {
    fn stream(&self) -> bool {
        match self {
            Self::OpenAi(p) | Self::Responses(p) => p.stream,
            Self::Anthropic(p) => p.stream,
        }
    }
    fn prompt_text(&self) -> String {
        let msgs = match self {
            Self::OpenAi(p) | Self::Responses(p) => &p.messages,
            Self::Anthropic(p) => &p.messages,
        };
        msgs.iter()
            .filter(|m| m.role() == Role::User)
            .map(|m| m.content())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub async fn handle_model_route(
    ctx: Arc<HttpContext>,
    sub: &str,
    method: &Method,
    headers: &HeaderMap,
    body: Incoming,
    peer_ip: IpAddr,
) -> ServerResult<Response<BoxedBody>> {
    if method == Method::GET && sub == "/models" {
        let loaded = ctx.provider.current_model().await;
        let data = loaded
            .as_ref()
            .map(|m| {
                vec![ModelEntry {
                    id: &m.label,
                    object: "model",
                    created: now_secs(),
                    owned_by: "tessari-chat",
                }]
            })
            .unwrap_or_default();
        let json = serde_json::to_vec(&ModelList {
            object: "list",
            data,
        })
        .unwrap_or_default();
        return Ok(http_response(StatusCode::OK, "application/json", json));
    }

    if sub != "/chat/completions"
        && sub != "/responses"
        && sub != "/messages"
        && sub != "/messages/count_tokens"
    {
        return Err(ServerError::NotFound);
    }
    let content_type = headers
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(ServerError::UnsupportedMediaType);
    }
    let bytes = Limited::new(body, ctx.settings.max_body_bytes)
        .collect()
        .await
        .map_err(|_| ServerError::PayloadTooLarge)?
        .to_bytes();

    if sub == "/messages/count_tokens" {
        let out = parse_anthropic_count_tokens(&bytes)?;
        return Ok(http_response(StatusCode::OK, "application/json", out));
    }

    let parsed = match sub {
        "/chat/completions" => ParsedProtocol::OpenAi(parse_openai_chat(&bytes)?),
        "/responses" => ParsedProtocol::Responses(parse_responses_request(&bytes)?),
        _ => ParsedProtocol::Anthropic(parse_anthropic_messages(&bytes)?),
    };
    let anthropic_wire = matches!(parsed, ParsedProtocol::Anthropic(_));
    let loaded = ctx
        .provider
        .current_model()
        .await
        .ok_or(ServerError::ModelNotLoaded)?;

    // Bounded backlog: queue permits = max_in_flight, so excess arrivals fail fast with 503.
    let queue_permit = ctx
        .queue_sem
        .clone()
        .try_acquire_owned()
        .map_err(|_| ServerError::ServerBusy)?;
    let model_permit = tokio::time::timeout(
        Duration::from_secs(15),
        ctx.model_sem.clone().acquire_owned(),
    )
    .await
    .map_err(|_| ServerError::ServerBusy)?
    .map_err(|_| ServerError::ServerBusy)?;

    let endpoint_label = match sub {
        "/chat/completions" => "chat/completions",
        "/responses" => "responses",
        _ => "messages",
    };
    let prompt_text = parsed.prompt_text();
    let stream_flag = parsed.stream();
    let secret_owned = if ctx.settings.api_key.is_empty() {
        None
    } else {
        Some(ctx.settings.api_key.clone())
    };
    let guard = ctx.telemetry.begin(
        endpoint_label,
        &peer_ip.to_string(),
        &loaded.label,
        &prompt_text,
        secret_owned.as_deref(),
    );
    let (messages, tools) = match parsed {
        ParsedProtocol::OpenAi(p) | ParsedProtocol::Responses(p) => (p.messages, p.tools),
        ParsedProtocol::Anthropic(p) => (p.messages, p.tools),
    };
    let chat_req = build_chat_request(
        messages,
        tools,
        &loaded.label,
        loaded.engine_id.clone(),
        ChatId::new(),
    )?;
    let model_label = loaded.label.clone();
    let timeout_secs = ctx.settings.request_timeout_secs;

    if !stream_flag {
        drop(queue_permit);
        return run_non_stream(
            loaded.engine,
            chat_req,
            &model_label,
            sub,
            secret_owned,
            guard,
            timeout_secs,
        )
        .await
        .map(|bytes| http_response(StatusCode::OK, "application/json", bytes));
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Frame<Bytes>, std::io::Error>>(32);
    let anthropic_sse = anthropic_wire;
    let sub_owned = sub.to_string();
    tokio::spawn(async move {
        let _model_permit = model_permit;
        drop(queue_permit);
        let start = Instant::now();
        let engine = loaded.engine;
        let mut stream = engine.stream_chat(chat_req);
        let mut encoder = match sub_owned.as_str() {
            "/responses" => {
                SseEncoder::Responses(ResponsesSseState::new(&make_id("resp"), &model_label))
            }
            "/messages" => {
                SseEncoder::Anthropic(AnthropicSseState::new(&make_id("msg"), &model_label))
            }
            _ => SseEncoder::OpenAi(OpenAiSseState::new(
                &make_id("chatcmpl"),
                now_secs(),
                &model_label,
            )),
        };
        let mut full_text = String::new();
        let mut pt = 0u64;
        let mut ct = 0u64;
        let mut ttft_ms: Option<u64> = None;
        if !send_frames(&tx, encoder.start()).await {
            return;
        }
        loop {
            let next = tokio::time::timeout(Duration::from_secs(timeout_secs), stream.next()).await;
            let Some(item) = (match next {
                Ok(v) => v,
                Err(_) => {
                    let msg = "stream idle timeout";
                    let body = ServerError::Timeout.body_bytes(anthropic_sse);
                    let _ = send_error_frame(&tx, &body, anthropic_sse).await;
                    guard.fail(msg, elapsed_ms(start), secret_owned.as_deref());
                    return;
                }
            }) else {
                break;
            };
            match item {
                Ok(ev) => {
                    if let EngineEvent::Token { delta } = &ev {
                        if !delta.is_empty() {
                            if ttft_ms.is_none() {
                                ttft_ms = Some(elapsed_ms(start));
                            }
                            full_text.push_str(delta);
                        }
                    }
                    if let EngineEvent::Usage {
                        prompt_tokens,
                        completion_tokens,
                        ..
                    } = &ev
                    {
                        pt = *prompt_tokens;
                        ct = *completion_tokens;
                    }
                    let done = matches!(ev, EngineEvent::Done);
                    if !send_frames(&tx, encoder.on_event(&ev)).await {
                        return;
                    }
                    if done {
                        break;
                    }
                }
                Err(e) => {
                    let body = ServerError::Upstream(e.to_string()).body_bytes(anthropic_sse);
                    let _ = send_error_frame(&tx, &body, anthropic_sse).await;
                    guard.fail(
                        "upstream stream error",
                        elapsed_ms(start),
                        secret_owned.as_deref(),
                    );
                    return;
                }
            }
        }
        if !send_frames(&tx, encoder.finish()).await {
            return;
        }
        guard.complete(
            pt,
            ct,
            elapsed_ms(start),
            ttft_ms,
            &full_text,
            secret_owned.as_deref(),
        );
    });

    let body_stream = StreamBody::new(futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    let boxed: BoxedBody = BodyExt::boxed(body_stream);
    let mut resp = Response::new(boxed);
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        "content-type",
        http::HeaderValue::from_static("text/event-stream"),
    );
    resp.headers_mut()
        .insert("cache-control", http::HeaderValue::from_static("no-cache"));
    Ok(resp)
}

async fn send_frames(
    tx: &tokio::sync::mpsc::Sender<Result<Frame<Bytes>, std::io::Error>>,
    frames: Vec<String>,
) -> bool {
    for f in frames {
        if tx.send(Ok(Frame::data(Bytes::from(f)))).await.is_err() {
            return false;
        }
    }
    true
}

async fn send_error_frame(
    tx: &tokio::sync::mpsc::Sender<Result<Frame<Bytes>, std::io::Error>>,
    body: &[u8],
    anthropic: bool,
) -> bool {
    let json = String::from_utf8_lossy(body).to_string();
    let frame = if anthropic {
        format!("event: error\ndata: {json}\n\n")
    } else {
        format!("data: {json}\n\ndata: [DONE]\n\n")
    };
    tx.send(Ok(Frame::data(Bytes::from(frame)))).await.is_ok()
}

fn elapsed_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

async fn run_non_stream(
    engine: Arc<dyn tessari_chat_core::engines::Engine>,
    chat_req: tessari_chat_core::engines::ChatRequest,
    model_label: &str,
    sub: &str,
    secret: Option<String>,
    guard: TelemetryGuard,
    timeout_secs: u64,
) -> ServerResult<Vec<u8>> {
    let start = Instant::now();
    let engine_hold = Arc::clone(&engine);
    let stream = engine_hold.stream_chat(chat_req);
    let collected = tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        collect_engine_stream(stream),
    )
    .await
    .map_err(|_| ServerError::Timeout)?;
    match collected {
        Ok(reply) => {
            let bytes = match sub {
                "/responses" => {
                    build_responses_object(&make_id("resp"), now_secs(), model_label, &reply)
                }
                "/messages" => build_anthropic_message(&make_id("msg"), model_label, &reply),
                _ => build_openai_completion(&make_id("chatcmpl"), now_secs(), model_label, &reply),
            };
            guard.complete(
                reply.prompt_tokens,
                reply.completion_tokens,
                elapsed_ms(start),
                None,
                &reply.text,
                secret.as_deref(),
            );
            Ok(bytes)
        }
        Err(e) => {
            guard.fail(&e.safe_message(), elapsed_ms(start), secret.as_deref());
            Err(e)
        }
    }
}

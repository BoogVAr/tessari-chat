//! Composition-root store: the `ChatStore` port over storage and engines.
//!
//! Engine work (child processes, HTTP streams, timers) needs a tokio runtime
//! while GPUI drives its own executor; every engine-touching async operation
//! is bridged onto the shared runtime with `crate::runtime::bridge`.

use std::path::PathBuf;
use std::sync::Arc;

use futures::StreamExt;
use tessari_chat_core::chats::{Chat, Role};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_types::{ChatId, EngineId};
use tessari_chat_ui::views::{ChatStore, DownloadEvent, LoadPreset, ModelListItem, StreamEvent};

use crate::runtime::{bridge, tokio_runtime};

/// llama-server binary for the embedded runtime (dev default: reuse a local build).
pub fn llama_server_binary() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("TESSARI_CHAT_LLAMA_SERVER") {
        let path = PathBuf::from(custom);
        if path.exists() {
            return Some(path);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let candidate = home
        .join("Library/Application Support/Atomic Chat/data/llamacpp-upstream/backends/b13494/macos-arm64/build/bin/llama-server");
    candidate.exists().then_some(candidate)
}

/// Which engine family serves a model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadRoute {
    /// GGUF single file → managed llama-server.
    LlamaCpp,
    /// Safetensors file or model directory → mlx_lm.server sidecar.
    Mlx,
    /// `.strata` pack (or Strata-compatible GGUF) → Strata control CLI.
    Strata,
}

/// Picks the engine family from the model path (W-X3 format routing).
fn route_load(path: &std::path::Path) -> Result<LoadRoute, String> {
    // `strata://<size>` names an INSTALLED Strata model (run config) — one
    // entry per model, like the Strata app shows, not one per file.
    if path.to_string_lossy().starts_with("strata://") {
        return Ok(LoadRoute::Strata);
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
    {
        return Ok(LoadRoute::LlamaCpp);
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("strata"))
    {
        return Ok(LoadRoute::Strata);
    }
    if path.is_dir()
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("safetensors"))
    {
        return Ok(LoadRoute::Mlx);
    }
    Err(format!(
        "no engine available for model format: {}",
        path.display()
    ))
}

/// CompactHistory (W-X5): asks the model to summarize the older part of the
/// history, then records a `Compaction` so the following rounds only see the
/// kept tail plus an ephemeral summary note. Nothing is deleted from
/// storage; a chat that was already compacted is left alone.
async fn compact_history_for_chat(
    chats: &tessari_chat_storage::chats::ChatService,
    engine: &Arc<dyn Engine>,
    engine_id: EngineId,
    chat_id: ChatId,
    model: String,
    keep_recent: usize,
    compactions: &Arc<std::sync::Mutex<std::collections::HashMap<ChatId, Compaction>>>, // bgv-allow(shared-map-lock): same map as the store field — single stream_reply worker, guard dropped before every `.await`
) -> bool {
    if compactions
        .lock()
        .ok()
        .is_some_and(|map| map.contains_key(&chat_id))
    {
        return false;
    }
    let chat = match chats.get_chat(chat_id).await {
        Ok(chat) => chat,
        Err(_) => return false,
    };
    let messages = chat.messages();
    if messages.len() <= keep_recent {
        return false;
    }
    let keep_from = messages[messages.len() - keep_recent].created_at();
    let transcript = messages[..messages.len() - keep_recent]
        .iter()
        .map(|message| format!("{:?}: {}", message.role(), message.content()))
        .collect::<Vec<_>>()
        .join("\n");
    let transcript: String = transcript
        .chars()
        .rev()
        .take(100_000)
        .collect::<Vec<_>>()
        .iter()
        .rev()
        .collect();
    let mut history = Vec::new();
    for (role, text) in [
        (
            tessari_chat_core::chats::Role::System,
            "Summarize the conversation so far in a few sentences. Keep the facts, names, decisions and open tasks; write in the conversation's language.".to_string(),
        ),
        (tessari_chat_core::chats::Role::User, transcript),
    ] {
        if let Ok(message) = tessari_chat_core::chats::ChatMessage::new(
            tessari_chat_types::MessageId::new(),
            chat_id,
            role,
            text,
            std::time::SystemTime::now(),
        ) {
            history.push(message);
        }
    }
    let Ok(request) = ChatRequest::new(chat_id, engine_id, history, model) else {
        return false;
    };
    let request = request.with_effort(None);
    // The summary round must not leak tokens into the live reply stream.
    let quiet = |_event: std::result::Result<StreamEvent, String>| {};
    let summary_cancel = std::sync::atomic::AtomicBool::new(false);
    let outcome = stream_round(engine, request, &quiet, &summary_cancel).await;
    let mut compacted = false;
    if let Ok(outcome) = outcome {
        let summary = outcome.text.trim().to_string();
        if !summary.is_empty() {
            let _ = compactions.lock().map(|mut map| {
                map.insert(chat_id, Compaction { summary, keep_from });
            });
            compacted = true;
        }
    }
    compacted
}

/// Parses the supported-levels list out of a reasoning_effort rejection, when
/// the server names one (LM Studio/llama.cpp: `supported levels: low, medium,
/// xhigh`). Returns None for any other error.
fn parse_supported_efforts(error: &str) -> Option<Vec<String>> {
    let lower = error.to_ascii_lowercase();
    let start = lower
        .find("supported levels:")
        .map(|at| at + "supported levels:".len())
        .or_else(|| {
            lower
                .find("supported efforts are")
                .map(|at| at + "supported efforts are".len())
        })?;
    // The list ends at the first JSON/string boundary after it.
    let tail = &error[start..];
    let end = tail.find(['"', '}', '\n', '\r']).unwrap_or(tail.len());
    let cleaned = tail[..end]
        .trim()
        .trim_end_matches('.')
        .replace(" and ", ",");
    let levels = cleaned
        .split(',')
        .map(str::trim)
        .map(|level| level.trim_matches(|ch: char| ch == '\'').trim().to_string())
        .filter(|level| !level.is_empty())
        .collect::<Vec<_>>();
    if levels.is_empty() {
        None
    } else {
        Some(levels)
    }
}

/// Streams one agent round, forwarding events live. Returns a typed
/// `RoundOutcome` with protocol tool calls, unread-marker flag, finish reason
/// and usage, or the engine's error string.
#[derive(Default)]
struct RoundAccum {
    text: String,
    reasoning: String,
    saw_output: bool,
}

/// Pure transient-transport predicate: retries only connection/timeout transport
/// failures and never HTTP 4xx validation/auth refusals.
pub(crate) fn is_transient_transport_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    if lower.contains("http 4")
        || lower.contains("400")
        || lower.contains("401")
        || lower.contains("403")
        || lower.contains("404")
        || lower.contains("422")
        || lower.contains("validation")
    {
        return false;
    }
    lower.contains("error sending request")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("connection reset")
        || lower.contains("connection closed")
        || lower.contains("incomplete message")
}

pub(crate) async fn stream_round(
    engine: &Arc<dyn Engine>,
    request: ChatRequest,
    send: &(dyn Fn(std::result::Result<StreamEvent, String>) + Sync),
    cancel: &std::sync::atomic::AtomicBool,
) -> std::result::Result<crate::loop_guard::RoundOutcome, String> {
    use crate::loop_guard::{RoundCall, RoundOutcome};
    use std::sync::atomic::Ordering;

    let mut text = String::new();
    let mut reasoning = String::new();
    let mut native_calls: Vec<RoundCall> = Vec::new();
    let mut stream_unread = false;
    let mut finish_reason: Option<String> = None;
    let mut prompt_tokens: u64 = 0;
    let mut completion_tokens: u64 = 0;
    let mut stream = engine.stream_chat(request);
    loop {
        if cancel.load(Ordering::Relaxed) {
            // Stop pressed: dropping the stream cancels the request and no
            // partial tool call from a cancelled stream is ever executed.
            return Ok(RoundOutcome {
                text,
                calls: Vec::new(),
                unread: false,
                finish_reason,
                prompt_tokens,
                completion_tokens,
                reasoning,
            });
        }
        let next = stream.next().await;
        let Some(event) = next else {
            break;
        };
        if cancel.load(Ordering::Relaxed) {
            return Ok(RoundOutcome {
                text,
                calls: Vec::new(),
                unread: false,
                finish_reason,
                prompt_tokens,
                completion_tokens,
                reasoning,
            });
        }
        match event {
            Ok(EngineEvent::Token { delta }) => {
                text.push_str(&delta);
                send(Ok(StreamEvent::Token(delta)));
            }
            Ok(EngineEvent::Reasoning { delta }) => {
                reasoning.push_str(&delta);
                send(Ok(StreamEvent::Reasoning(delta)));
            }
            Ok(EngineEvent::ToolCall {
                id,
                name,
                arguments,
            }) => {
                send(Ok(StreamEvent::ToolCall {
                    name: name.clone(),
                    target: tessari_chat_infrastructure::tools::describe_call(&name, &arguments),
                    arguments: arguments.clone(),
                }));
                let id = if id.is_empty() {
                    format!("call_native_{}", native_calls.len())
                } else {
                    id
                };
                native_calls.push(RoundCall {
                    id,
                    name,
                    arguments,
                });
            }
            Ok(EngineEvent::UnreadToolCall) => {
                stream_unread = true;
            }
            Ok(EngineEvent::FinishReason { reason }) => {
                finish_reason = Some(reason);
            }
            Ok(EngineEvent::Usage {
                prompt_tokens: round_prompt,
                completion_tokens: round_completion,
                reasoning_tokens: round_reasoning,
            }) => {
                prompt_tokens = prompt_tokens.saturating_add(round_prompt);
                completion_tokens = completion_tokens.saturating_add(round_completion);
                send(Ok(StreamEvent::Usage {
                    prompt_tokens: round_prompt,
                    completion_tokens: round_completion,
                    reasoning_tokens: round_reasoning,
                }));
            }
            Ok(EngineEvent::Done) => break,
            Ok(EngineEvent::ToolDraft {
                index,
                name,
                target,
                bytes,
                lines,
                tail,
                ..
            }) => {
                send(Ok(StreamEvent::ToolDraft {
                    index,
                    name,
                    target,
                    bytes,
                    lines,
                    tail,
                }));
            }
            Err(error) => return Err(error.to_string()),
        }
    }

    // Native OpenAI tool_calls are authoritative; inline Hermes XML / JSON
    // tool_call markup is only recovered when the engine produced none, so a
    // single model intent never runs twice. Unclosed/unparsed blocks never run.
    if native_calls.is_empty() {
        let (clean, xml_calls, xml_unread) =
            tessari_chat_infrastructure::tools::extract_tool_calls(&text);
        let mut calls: Vec<RoundCall> = Vec::with_capacity(xml_calls.len());
        for (pos, (name, arguments)) in xml_calls.into_iter().enumerate() {
            send(Ok(StreamEvent::ToolCall {
                name: name.clone(),
                target: tessari_chat_infrastructure::tools::describe_call(&name, &arguments),
                arguments: arguments.clone(),
            }));
            calls.push(RoundCall {
                id: format!("call_xml_{pos}"),
                name,
                arguments,
            });
        }
        return Ok(RoundOutcome {
            text: clean,
            calls,
            unread: stream_unread || xml_unread > 0,
            finish_reason,
            prompt_tokens,
            completion_tokens,
            reasoning,
        });
    }
    Ok(RoundOutcome {
        text: crate::loop_guard::clean_assistant_text(&text),
        calls: native_calls,
        unread: stream_unread,
        finish_reason,
        prompt_tokens,
        completion_tokens,
        reasoning,
    })
}

/// Persists one chat row (and its usage when it is a final answer with tokens)
/// without aborting silently: returns a String error for the worker to surface.
async fn append_chat_row(
    chats: &tessari_chat_storage::chats::ChatService,
    chat_id: ChatId,
    role: Role,
    content: String,
    prompt_tokens: u64,
    completion_tokens: u64,
) -> std::result::Result<(), String> {
    append_chat_row_with_reasoning(
        chats,
        chat_id,
        role,
        content,
        prompt_tokens,
        completion_tokens,
        "",
    )
    .await
}

async fn append_chat_row_with_reasoning(
    chats: &tessari_chat_storage::chats::ChatService,
    chat_id: ChatId,
    role: Role,
    content: String,
    prompt_tokens: u64,
    completion_tokens: u64,
    reasoning: &str,
) -> std::result::Result<(), String> {
    let reasoning_opt = if reasoning.trim().is_empty() {
        None
    } else {
        Some(reasoning.to_string())
    };
    let message = chats
        .append_message_with_reasoning(chat_id, role, content, Vec::new(), reasoning_opt)
        .await
        .map_err(|error| error.to_string())?;
    if completion_tokens > 0 {
        chats
            .set_message_usage(chat_id, message.id(), prompt_tokens, completion_tokens)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The newest installed binary of a registry engine family
/// (`<engines_root>/<id>/<tag>/bin/<server binary>`), picked by the numeric
/// part of the tag. Manifest providers (turboquant, prism) install into the
/// same layout, so one scanner serves them all.
fn newest_registry_binary(engines_root: &std::path::Path, id: &str) -> Option<PathBuf> {
    let tags = std::fs::read_dir(engines_root.join(id)).ok()?;
    let mut best: Option<(u32, PathBuf)> = None;
    for entry in tags.flatten() {
        let bin = entry
            .path()
            .join("bin")
            .join(tessari_chat_infrastructure::engines::server_binary_name());
        if !bin.is_file() {
            continue;
        }
        let tag = entry.file_name().to_string_lossy().into_owned();
        // Tags are `b13638` (llama.cpp), `b10269-1.7.0` (TurboQuant) and
        // `prism-b12387-38ae4ab` (Prism): the build number is the first
        // digit run after a `b`.
        let number = tag.find('b').map(|at| &tag[at + 1..]).and_then(|rest| {
            rest.chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>()
                .parse::<u32>()
                .ok()
        });
        let Some(number) = number else { continue };
        if best
            .as_ref()
            .is_none_or(|(best_number, _)| number > *best_number)
        {
            best = Some((number, bin));
        }
    }
    best.map(|(_, bin)| bin)
}

/// The active engine slot; `load_model` replaces it.
pub struct ActiveEngine {
    /// Engine currently serving replies.
    pub engine: Option<Arc<dyn Engine>>,
    /// Identifier of the active engine.
    pub id: EngineId,
    /// Display label of the active model.
    pub label: String,
}

/// Storage + engine port implementation injected into the UI.
/// One pending write-tool approval slot entry.
struct PendingApproval {
    id: String,
    chat_key: String,
    name: String,
    sender: tokio::sync::oneshot::Sender<bool>,
}
/// One pending `ask_user_question` call: (request id, answer batch sender back to worker).
type PendingUserQuestion = (
    String,
    tokio::sync::oneshot::Sender<Vec<tessari_chat_ui::UserQuestionAnswer>>,
);

/// Runs one interactive question bridge: arms the oneshot slot, emits the card
/// event, waits with 100 ms cancel polls, clears its matching slot and returns
/// either the dsh JSON answer render or exact dsh abort error text.
async fn run_user_question_bridge<F>(
    slot: &tokio::sync::Mutex<Option<PendingUserQuestion>>,
    qid: &str,
    questions: Vec<tessari_chat_ui::UserQuestionItem>,
    send: &F,
    cancel: &std::sync::atomic::AtomicBool,
) -> String
where
    F: Fn(Result<StreamEvent, String>),
{
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    *slot.lock().await = Some((qid.to_string(), tx));
    send(Ok(StreamEvent::UserQuestion(
        tessari_chat_ui::UserQuestionPrompt {
            id: qid.to_string(),
            questions,
        },
    )));
    let mut answer_batch: Option<Vec<tessari_chat_ui::UserQuestionAnswer>> = None;
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        match tokio::time::timeout(std::time::Duration::from_millis(100), &mut rx).await {
            Ok(Ok(batch)) => {
                answer_batch = Some(batch);
                break;
            }
            Ok(Err(_)) => break,
            Err(_) => continue,
        }
    }
    {
        let mut guard = slot.lock().await;
        if guard
            .as_ref()
            .map(|(pending_id, _)| pending_id == qid)
            .unwrap_or(false)
        {
            *guard = None;
        }
    }
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return format!(
            "error: {}",
            tessari_chat_infrastructure::tools::ASK_USER_ABORTED_MESSAGE
        );
    }
    match answer_batch {
        Some(batch) => {
            let mapped: Vec<tessari_chat_infrastructure::tools::AskAnswer> = batch
                .into_iter()
                .map(|a| tessari_chat_infrastructure::tools::AskAnswer {
                    id: a.id,
                    selected: a.selected,
                    custom: a.custom,
                })
                .collect();
            tessari_chat_infrastructure::tools::format_ask_user_answers(&mapped)
        }
        None => format!(
            "error: {}",
            tessari_chat_infrastructure::tools::ASK_USER_ABORTED_MESSAGE
        ),
    }
}

/// Storage domain services handed over by the composition root.
pub struct StorageServices {
    /// Conversation persistence.
    pub chats: tessari_chat_storage::chats::ChatService,
    /// Skills registry.
    pub skills: tessari_chat_storage::skills::SkillsService,
    /// Installed engines registry.
    pub engines: tessari_chat_storage::engines::EnginesService,
    /// Per-model launch settings.
    pub model_settings: tessari_chat_storage::model_settings::ModelSettingsService,
    /// App-level settings (context compaction, system prompt, defaults).
    pub settings: tessari_chat_storage::settings::SettingsService,
    /// MCP servers configuration service.
    pub mcp_servers: tessari_chat_storage::mcp_servers::McpServersService,
    /// Cloud providers configuration service.
    pub cloud_providers: tessari_chat_storage::cloud_providers::CloudProvidersService,
}

pub struct StorageStore {
    services: StorageServices,
    ssh_hosts: Option<tessari_chat_storage::ssh_hosts::SshHostService>,
    plugins_service: Option<tessari_chat_storage::plugins::PluginsService>,
    plugins_root: PathBuf,
    hook_handle: crate::hook_runtime::HookRuntimeHandle,
    ssh_config_path: Option<PathBuf>,
    ssh_transport: std::sync::Arc<dyn tessari_chat_infrastructure::ssh_transport::SshTransport>,
    /// Root of the installed engines (`<data root>/engines`).
    engines_root: PathBuf,
    /// Folders scanned for system and installed skills (source, dir).
    skill_dirs: Vec<(&'static str, PathBuf)>,
    engine: Arc<dyn Engine>,
    engine_id: EngineId,
    active: Arc<tokio::sync::RwLock<ActiveEngine>>,
    server_manager: Arc<tessari_chat_infrastructure::server::ServerManager>,
    mcp_manager: Arc<crate::mcp_manager::McpManager>,
    mcp_oauth_opener: Arc<dyn Fn(&str) + Send + Sync>,
    discovery: tessari_chat_infrastructure::models_discovery::ModelDiscovery,
    models_dir_setting: std::sync::Arc<std::sync::RwLock<String>>,
    /// Set by `cancel_reply`: the in-flight stream worker sees it between
    /// engine events, drops the engine stream (cancelling the request) and
    /// persists whatever text already arrived.
    reply_cancel: Arc<std::sync::atomic::AtomicBool>,
    /// Pending write-tool approval: the stream worker waits on the receiver
    /// while the UI shows the approvals dock; `resolve_tool_approval` sends
    /// the decision. The guard is never held across an `.await`.
    tool_approval: Arc<tokio::sync::Mutex<Option<PendingApproval>>>,
    /// Pending `ask_user_question` batch: worker waits on oneshot and polls
    /// `reply_cancel` on a bounded 100 ms interval so Stop never hangs it.
    user_question: Arc<tokio::sync::Mutex<Option<PendingUserQuestion>>>,
    /// Tools the user chose "Always in chat" for, scoped per chat key.
    always_allow: Arc<std::sync::Mutex<crate::tool_gate::ApprovalMemory>>,
    /// Per-chat history compactions (W-X5 context policy): once the window
    /// fills, CompactHistory keeps the last N messages engine-visible and
    /// leads with an ephemeral summary of the older ones.
    /// Recent app events (engine errors, tool calls, loads, stream ends) —
    /// the diagnosability backbone the Monitor page shows. Tiny deque
    /// (UI thread + stream worker), guard never across `.await`.
    event_log: Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    /// Log file the same events append to (`<data root>/logs/events.log`).
    log_file: PathBuf,
    compactions: Arc<std::sync::Mutex<std::collections::HashMap<ChatId, Compaction>>>, // bgv-allow(shared-map-lock): single stream_reply worker, guard dropped before every `.await`, no iteration need — same discipline as `always_allow` above
}

/// Ollama presence: (CLI installed, server answering, served models).
async fn ollama_status_inner() -> (bool, bool, Vec<String>) {
    let installed = tessari_chat_infrastructure::engines::paths::resolve_ollama().is_some();
    let models = tessari_chat_infrastructure::engines::paths::ollama_models().await;
    (installed, models.is_some(), models.unwrap_or_default())
}

/// Starts the Ollama server (`ollama serve`, detached) when the CLI is
/// installed but nothing answers on 11434. Returns (running, models).
async fn start_ollama_inner() -> Result<(bool, Vec<String>), String> {
    if let Some(models) = tessari_chat_infrastructure::engines::paths::ollama_models().await {
        return Ok((true, models));
    }
    let binary = tessari_chat_infrastructure::engines::paths::resolve_ollama()
        .ok_or_else(|| "ollama CLI not found on this system".to_string())?;
    tokio::process::Command::new(&binary)
        .arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("ollama serve launch: {error}"))?;
    for _ in 0..30 {
        if let Some(models) = tessari_chat_infrastructure::engines::paths::ollama_models().await {
            return Ok((true, models));
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    Err("ollama did not start answering on 127.0.0.1:11434 within 15 s".to_string())
}

/// Points the active engine at the local Ollama server (first served
/// model) and returns its label.
async fn connect_ollama_inner(
    engines: tessari_chat_storage::engines::EnginesService,
    active: Arc<tokio::sync::RwLock<ActiveEngine>>,
    event_log: &Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    log_file: &std::path::Path,
) -> Result<String, String> {
    let _ = tessari_chat_infrastructure::engines::paths::ollama_models()
        .await
        .ok_or_else(|| "ollama not answering on 127.0.0.1:11434".to_string())?;
    let chat_models = tessari_chat_infrastructure::engines::paths::ollama_chat_models()
        .await
        .unwrap_or_default();
    let model = chat_models
        .first()
        .ok_or_else(|| {
            "ollama serves no chat models — pull one first (ollama pull <model>)".to_string()
        })?
        .clone();
    let id = format!("ollama|{model}");
    engines
        .register(
            id,
            tessari_chat_storage::engines::EngineKind::Remote,
            model.clone(),
            String::new(),
            "http://127.0.0.1:11434/v1".to_string(),
        )
        .await
        .map_err(|error| error.to_string())?;
    let engine = tessari_chat_infrastructure::engines::OpenAiCompatibleEngine::new(
        EngineId::new("remote"),
        "http://127.0.0.1:11434/v1",
        model.clone(),
    )
    .map_err(|error| error.to_string())?;
    let mut slot = active.write().await;
    slot.engine = Some(Arc::new(engine));
    slot.id = EngineId::new("remote");
    slot.label = model.clone();
    record_event(
        event_log,
        log_file,
        "load",
        &format!("connected ollama model {model}"),
    );
    Ok(model)
}

/// Writes one event line into the ring buffer and appends it to the file.
/// Shared by `StorageStore::log_event` and the stream worker (which holds
/// only the two handles, not the whole store).
fn record_event(
    log: &Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    file: &std::path::Path,
    kind: &str,
    message: &str,
) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| {
            let seconds = duration.as_secs() % 86_400;
            format!(
                "{:02}:{:02}:{:02}",
                seconds / 3_600,
                (seconds / 60) % 60,
                seconds % 60
            )
        })
        .unwrap_or_else(|_| "??:??:??".to_string());
    let line = format!("{stamp} {kind} {message}");
    if let Ok(mut log) = log.lock() {
        while log.len() >= 300 {
            log.pop_front();
        }
        log.push_back(line.clone());
    }
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut file| {
            use std::io::Write as _;
            writeln!(file, "{line}")
        });
}

/// One applied history compaction: messages older than `keep_from` are
/// dropped from the engine-visible history and replaced by an ephemeral
/// system note carrying `summary`.
#[derive(Debug, Clone)]
struct Compaction {
    /// Model-written summary of the compacted part.
    summary: String,
    /// Messages at or after this timestamp stay visible.
    keep_from: std::time::SystemTime,
}

fn open_mcp_oauth_browser(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = url;
        tracing::warn!("MCP OAuth browser opening is supported on macOS only in this build");
    }
}

impl StorageStore {
    /// Composes the store from opened storage and the configured engine.
    pub fn new(
        services: StorageServices,
        engines_root: PathBuf,
        skill_dirs: Vec<(&'static str, PathBuf)>,
        engine: Arc<dyn Engine>,
        engine_id: EngineId,
        label: String,
        discovery: tessari_chat_infrastructure::models_discovery::ModelDiscovery,
    ) -> Self {
        // The log sits next to the engines root: `<data root>/logs/events.log`.
        let log_file = engines_root
            .parent()
            .map(|root| root.join("logs").join("events.log"))
            .unwrap_or_else(|| PathBuf::from("events.log"));
        let slot_engine = engine.clone();
        let slot_id = engine_id.clone();
        let active = Arc::new(tokio::sync::RwLock::new(ActiveEngine {
            engine: Some(slot_engine),
            id: slot_id,
            label: label.clone(),
        }));
        let server_manager = Arc::new(tessari_chat_infrastructure::server::ServerManager::new(
            crate::server_bridge::provider_from_active(Arc::clone(&active)),
        ));
        let mcp_manager = Arc::new(crate::mcp_manager::McpManager::new(
            services.mcp_servers.clone(),
        ));
        let plugins_root = engines_root
            .parent()
            .map(|p| p.join("plugins"))
            .unwrap_or_else(|| PathBuf::from("plugins"));
        Self {
            mcp_manager,
            mcp_oauth_opener: Arc::new(open_mcp_oauth_browser),
            ssh_hosts: None,
            plugins_service: None,
            plugins_root,
            hook_handle: crate::hook_runtime::HookRuntimeHandle::default(),
            ssh_config_path: None,
            ssh_transport: std::sync::Arc::new(
                tessari_chat_infrastructure::ssh_transport::SystemSshTransport::default(),
            ),
            services,
            engines_root,
            skill_dirs,
            engine,
            engine_id,
            active,
            server_manager,
            discovery,
            models_dir_setting: std::sync::Arc::new(std::sync::RwLock::new(String::new())),
            reply_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            tool_approval: Arc::new(tokio::sync::Mutex::new(None)),
            user_question: Arc::new(tokio::sync::Mutex::new(None)),
            always_allow: Arc::new(std::sync::Mutex::new(
                crate::tool_gate::ApprovalMemory::default(),
            )),
            compactions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            event_log: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new())),
            log_file,
        }
    }

    /// Attaches the SSH host registry service for `Remote` chats.
    pub fn with_ssh_hosts(
        mut self,
        ssh_hosts: tessari_chat_storage::ssh_hosts::SshHostService,
    ) -> Self {
        self.ssh_hosts = Some(ssh_hosts);
        self
    }

    /// Attaches the plugin registry service.
    pub fn with_plugins_service(
        mut self,
        plugins: tessari_chat_storage::plugins::PluginsService,
    ) -> Self {
        self.plugins_service = Some(plugins);
        self
    }

    /// Overrides the home `plugins` directory (defaults to `<data root>/plugins`).
    pub fn with_plugins_root(mut self, root: PathBuf) -> Self {
        self.plugins_root = root;
        self
    }

    /// Rebuilds the active declarative/command hook snapshot from enabled plugin rows.
    pub async fn refresh_hook_runtime(&self) -> usize {
        match &self.plugins_service {
            Some(svc) => self.hook_handle.refresh(svc, &self.plugins_root).await,
            None => 0,
        }
    }

    /// Bounded snapshot of recent hook audit records (newest last).
    pub fn hook_audit_snapshot(
        &self,
    ) -> Vec<tessari_chat_infrastructure::plugins::hooks::HookAuditItem> {
        self.hook_handle.audit_snapshot()
    }

    /// Overrides the `~/.ssh/config` path read on explicit preview requests.
    pub fn with_ssh_config_path(mut self, path: PathBuf) -> Self {
        self.ssh_config_path = Some(path);
        self
    }

    /// Injects the SSH transport implementation used by `Remote` chats.
    pub fn with_ssh_transport(
        mut self,
        transport: impl Into<
            std::sync::Arc<dyn tessari_chat_infrastructure::ssh_transport::SshTransport>,
        >,
    ) -> Self {
        self.ssh_transport = transport.into();
        self
    }

    /// Answers a pending tool approval and atomically records chat-scoped "Always".
    pub async fn resolve_tool_approval(&self, allowed: bool, remember_for_chat: bool) {
        let pending = self.tool_approval.lock().await.take();
        if let Some(p) = pending {
            if let Ok(mut m) = self.always_allow.lock() {
                m.record_decision(&p.chat_key, &p.name, allowed, remember_for_chat);
            }
            let _ = p.sender.send(allowed);
        }
    }

    /// Answers (or completes with skipped batch) the pending `ask_user_question` call.
    pub async fn resolve_user_question(&self, answers: Vec<tessari_chat_ui::UserQuestionAnswer>) {
        let pending = self.user_question.lock().await.take();
        if let Some((_, sender)) = pending {
            let _ = sender.send(answers);
        }
    }

    /// Records one app event in the ring buffer and (best effort) the log
    /// file. `kind` is a short stable tag (`error`, `tool`, `load`, `stream`).
    pub fn log_event(&self, kind: &str, message: &str) {
        record_event(&self.event_log, &self.log_file, kind, message);
    }

    /// The recent app events, oldest first (the Monitor log view).
    pub fn recent_events(&self) -> Vec<String> {
        self.event_log
            .lock()
            .map(|log| log.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// `/compact` (composer command): compacts the chat's history on demand
    /// — the W-X5 CompactHistory policy applied immediately, ignoring the
    /// threshold. Returns whether a compaction actually happened.
    pub async fn compact_chat(&self, chat_id: ChatId) -> Result<bool, String> {
        if self.plugins_service.is_some() {
            let _ = self.refresh_hook_runtime().await;
        }
        if !self.hook_handle.is_empty() {
            let cwd = self
                .services
                .chats
                .get_chat(chat_id)
                .await
                .ok()
                .and_then(|c| c.working_dir().map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            let pc_out = self
                .hook_handle
                .fire(
                    chat_id,
                    crate::hook_runtime::HookEventInput::base(
                        tessari_chat_infrastructure::plugins::hooks::HookEvent::PreCompact,
                        cwd,
                        "manual",
                    )
                    .with_trigger("manual"),
                )
                .await;
            let _ = self
                .hook_handle
                .persist_emissions(&self.services.chats, chat_id, &pc_out.emissions)
                .await;
        }
        let (engine, engine_id) = {
            let active = self.active.read().await;
            match &active.engine {
                Some(engine) => (engine.clone(), active.id.clone()),
                None => (self.engine.clone(), self.engine_id.clone()),
            }
        };
        let model = self
            .services
            .chats
            .get_chat(chat_id)
            .await
            .map(|chat| chat.title().to_string())
            .unwrap_or_else(|_| "chat".to_string());
        let settings = self.load_app_settings().await;
        Ok(compact_history_for_chat(
            &self.services.chats,
            &engine,
            engine_id,
            chat_id,
            model,
            usize::from(settings.context.keep_recent_messages.max(1)),
            &self.compactions,
        )
        .await)
    }

    /// Starts the local model server at launch when `server_settings.auto_start` is set.
    pub async fn autostart_server(&self) -> std::result::Result<(), String> {
        let settings_service = self.services.settings.clone();
        let mgr = self.server_manager.clone();
        bridge(async move {
            let cfg = crate::server_bridge::load_settings(&settings_service).await;
            if cfg.auto_start {
                mgr.start(cfg).await.map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .await
    }

    /// Graceful shutdown: unloads the active engine so its server process
    /// (llama.cpp / MLX sidecar child) is terminated before the app exits.
    pub fn mcp_manager(&self) -> Arc<crate::mcp_manager::McpManager> {
        self.mcp_manager.clone()
    }

    pub fn with_mcp_manager(mut self, manager: crate::mcp_manager::McpManager) -> Self {
        self.mcp_manager = Arc::new(manager);
        self
    }

    pub fn with_mcp_oauth_opener<F>(mut self, opener: F) -> Self
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.mcp_oauth_opener = Arc::new(opener);
        self
    }

    pub async fn shutdown(&self) -> std::result::Result<(), String> {
        let _ = self.server_manager.stop().await;
        let mcp_manager = self.mcp_manager.clone();
        let _ = bridge(async move {
            mcp_manager
                .shutdown()
                .await
                .map_err(|error| error.to_string())
        })
        .await;
        crate::subagents::shared_subagents().cancel_all();
        tessari_chat_infrastructure::tools::shutdown_all_terminals_and_jobs();
        <Self as ChatStore>::unload_model(self).await
    }

    fn installed_skills_dir(&self) -> std::result::Result<PathBuf, String> {
        self.skill_dirs
            .iter()
            .find(|(source, _)| *source == "installed")
            .map(|(_, dir)| dir.clone())
            .ok_or_else(|| "installed skills directory is not configured".to_string())
    }
}

/// Parses todo_write arguments (dsh `{"todos": [{content, status}]}`, plus legacy `tasks`)
/// into checklist items; unknown shapes yield an empty list.
fn parse_todo_tasks(arguments: &str) -> Vec<tessari_chat_ui::TaskItem> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(arguments) else {
        return Vec::new();
    };
    value
        .get("todos")
        .or_else(|| value.get("tasks"))
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let content = item.get("content")?.as_str()?.to_string();
                    let status = item.get("status").and_then(serde_json::Value::as_str);
                    let done = matches!(status, Some("completed") | Some("done"));
                    Some(tessari_chat_ui::TaskItem { content, done })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Formats a finished tool call for the chat history. The target ("src/main.rs",
/// a command) rides in the header line — `[tool read_file src/main.rs]` — so
/// the model, and the chat's tool tree, sees WHICH file a result belongs to;
/// that was missing before and left read_file results context-disconnected.
pub(crate) fn tool_result_message(name: &str, arguments: &str, output: &str) -> String {
    let target = tessari_chat_infrastructure::tools::describe_call(name, arguments);
    if target.is_empty() {
        format!("[tool {name}] {output}")
    } else {
        format!("[tool {name} {target}] {output}")
    }
}

/// Formats the registered skills as Strata's `dsh-tool-skill` `<available_skills>`
/// `<system-reminder>` catalog (loaded via the 1-step `skill` tool, never folder probing).
pub(crate) fn skills_context_note_for_entries(
    entries: &[tessari_chat_infrastructure::tools::SkillEntry],
) -> String {
    let rows: Vec<String> = entries
        .iter()
        .map(|e| format!("- `{}`: {}", e.name, e.description))
        .collect();
    [
        "<system-reminder>".to_string(),
        "A skill is a reusable set of task-specific instructions. The following skills are available in this session:".to_string(),
        String::new(),
        "<available_skills>".to_string(),
        rows.join("\n"),
        "</available_skills>".to_string(),
        String::new(),
        "If the user names a skill, or the task clearly matches a skill's description, call the `skill` tool with the exact skill name before taking task actions. Load all applicable skills, then follow their full instructions. This catalog contains summaries only; do not infer or follow a skill's instructions until it has been loaded.".to_string(),
        "Use ONLY skill names listed in `<available_skills>`. To read a skill's reference files, call `read_skill_ref` with `skill` and `file` (relative path like `references/name.md`) — never guess absolute paths or use unlisted names.".to_string(),
        "</system-reminder>".to_string(),
    ]
    .join("\n")
}

async fn refresh_skills_inner(
    skills: tessari_chat_storage::skills::SkillsService,
    skill_dirs: Vec<(&'static str, PathBuf)>,
    plugins: Option<tessari_chat_storage::plugins::PluginsService>,
) -> std::result::Result<Vec<tessari_chat_ui::SkillItem>, String> {
    for (source, dir) in &skill_dirs {
        let found = tessari_chat_infrastructure::skills::scan_skills_dir(dir);
        let scanned = found
            .into_iter()
            .map(|skill| tessari_chat_storage::skills::ScannedSkill {
                name: skill.meta.name,
                description: skill.meta.description,
                path: skill.path,
            })
            .collect();
        let source = tessari_chat_storage::skills::SkillSource::parse(source)
            .ok_or_else(|| format!("unknown skill source {source}"))?;
        skills
            .sync_source(source, scanned)
            .await
            .map_err(|error| error.to_string())?;
    }
    // Custom registrations: re-read metadata, drop folders whose SKILL.md vanished.
    let rows = skills.list().await.map_err(|error| error.to_string())?;
    let mut existing = Vec::new();
    for row in &rows {
        if row.source == tessari_chat_storage::skills::SkillSource::Custom {
            let skill_md = std::path::Path::new(&row.path).join("SKILL.md");
            if let Ok(text) = std::fs::read_to_string(&skill_md) {
                let meta = tessari_chat_infrastructure::skills::parse_skill_md(&text);
                if meta.name != row.name || meta.description != row.description {
                    let _ = skills
                        .register_custom(meta.name, meta.description, row.path.clone())
                        .await;
                }
                existing.push(row.path.clone());
            }
        }
    }
    skills
        .prune_missing_custom(&existing)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(ps) = plugins {
        crate::plugin_sync::sync_plugin_skills(&ps, &skills).await?;
    }
    skills
        .list()
        .await
        .map(|rows| rows.into_iter().map(to_skill_item).collect())
        .map_err(|error| error.to_string())
}

pub(crate) fn skill_markdown_gate(name: &str, enabled: bool) -> std::result::Result<(), String> {
    if enabled {
        Ok(())
    } else {
        Err(tessari_chat_ui::skill_toggle::disabled_skill_notice(name))
    }
}

pub(crate) fn build_turn_skill_entries(
    records: &[tessari_chat_storage::skills::SkillRecord],
    search_dirs: &[std::path::PathBuf],
) -> (
    Vec<tessari_chat_infrastructure::tools::SkillEntry>,
    Vec<std::path::PathBuf>,
) {
    let custom_skill_folders: Vec<std::path::PathBuf> = records
        .iter()
        .filter(|record| {
            record.enabled && record.source == tessari_chat_storage::skills::SkillSource::Custom
        })
        .map(|record| std::path::PathBuf::from(&record.path))
        .collect();
    let mut entries = tessari_chat_infrastructure::tools::discover_skill_entries(
        search_dirs,
        &custom_skill_folders,
    );
    for record in records {
        if !entries.iter().any(|e| e.name == record.name) {
            entries.push(tessari_chat_infrastructure::tools::SkillEntry {
                name: record.name.clone(),
                description: record.description.clone(),
                folder: std::path::PathBuf::from(&record.path),
            });
        }
    }
    (entries, custom_skill_folders)
}

pub(crate) fn enabled_skill_entries_only(
    records: &[tessari_chat_storage::skills::SkillRecord],
    entries: Vec<tessari_chat_infrastructure::tools::SkillEntry>,
) -> Vec<tessari_chat_infrastructure::tools::SkillEntry> {
    let disabled_paths: std::collections::BTreeSet<&str> = records
        .iter()
        .filter(|r| !r.enabled)
        .map(|r| r.path.as_str())
        .collect();
    entries
        .into_iter()
        .filter(|e| !disabled_paths.contains(e.folder.to_string_lossy().as_ref()))
        .collect()
}

pub(crate) fn to_skill_item(
    row: tessari_chat_storage::skills::SkillRecord,
) -> tessari_chat_ui::SkillItem {
    let md_file = std::path::Path::new(&row.path).join("SKILL.md");
    let readable = std::fs::File::open(&md_file).is_ok();
    let load_error = tessari_chat_infrastructure::skills::skill_load_error(&row.name, readable);
    tessari_chat_ui::SkillItem {
        id: row.id,
        name: row.name,
        description: row.description,
        source: row.source.as_str().to_string(),
        path: row.path,
        enabled: row.enabled,
        load_error,
    }
}

fn to_engine_item(row: tessari_chat_storage::engines::EngineRecord) -> tessari_chat_ui::EngineItem {
    // Remote endpoints keep the base URL in the source field; surface it as
    // the install path so the UI can show it.
    let install_path = if row.kind == tessari_chat_storage::engines::EngineKind::Remote {
        row.source_url.clone()
    } else {
        row.install_path
    };
    tessari_chat_ui::EngineItem {
        id: row.id,
        kind: row.kind.as_str().to_string(),
        version: row.version,
        install_path,
    }
}

/// UI settings <-> storage record conversions (string encodings keep serde
/// off the UI/core enums; the storage row lives in the `model_settings`
/// keyspace).
fn record_from_settings(
    settings: &tessari_chat_ui::ModelLoadSettings,
) -> tessari_chat_storage::model_settings::ModelSettingsRecord {
    tessari_chat_storage::model_settings::ModelSettingsRecord {
        model_path: String::new(),
        preset: match settings.preset {
            tessari_chat_ui::views::LoadPreset::Balanced => "balanced",
            tessari_chat_ui::views::LoadPreset::FullPerformance => "full",
            tessari_chat_ui::views::LoadPreset::LeaveRoom => "room",
        }
        .to_string(),
        context_k: settings.context_k,
        gpu_layers: match settings.gpu_layers {
            tessari_chat_core::engines::GpuLayers::All => "all".to_string(),
            tessari_chat_core::engines::GpuLayers::None => "none".to_string(),
            tessari_chat_core::engines::GpuLayers::Count(count) => format!("count:{count}"),
        },
        threads: settings.threads,
        mlock: settings.mlock,
        draft_model_path: settings.draft_model_path.clone(),
        draft_max_tokens: settings.draft_max_tokens,
        cache_k: cache_flag(settings.kv_cache).to_string(),
        cache_v: cache_flag(settings.kv_cache).to_string(),
        flash_attn: settings.flash_attn,
        ssd_spill: settings.ssd_spill,
        moe_cache_mib: settings.moe_cache_mib,
        experts_in_ram: settings.experts_in_ram,
        drafting: if settings.dflash2 {
            "dflash2".to_string()
        } else {
            "mtp".to_string()
        },
    }
}

fn cache_flag(cache_type: tessari_chat_core::engines::CacheType) -> &'static str {
    cache_type.as_flag_value()
}

fn turbo_kv_failure_hint(turbo_kv: bool) -> &'static str {
    if turbo_kv {
        " - TurboQuant engine is required for turbo3/turbo4 KV cache (check turboquant install or network)"
    } else {
        ""
    }
}

fn settings_from_record(
    record: tessari_chat_storage::model_settings::ModelSettingsRecord,
) -> Option<tessari_chat_ui::ModelLoadSettings> {
    let preset = match record.preset.as_str() {
        "balanced" => tessari_chat_ui::views::LoadPreset::Balanced,
        "full" => tessari_chat_ui::views::LoadPreset::FullPerformance,
        "room" => tessari_chat_ui::views::LoadPreset::LeaveRoom,
        _ => return None,
    };
    let gpu_layers = match record.gpu_layers.as_str() {
        "all" => tessari_chat_core::engines::GpuLayers::All,
        "none" => tessari_chat_core::engines::GpuLayers::None,
        value => {
            let count = value.strip_prefix("count:")?.parse().ok()?;
            tessari_chat_core::engines::GpuLayers::Count(count)
        }
    };
    let cache = |value: &str| match value {
        "q8_0" => Some(tessari_chat_core::engines::CacheType::Q8_0),
        "q4_0" => Some(tessari_chat_core::engines::CacheType::Q4_0),
        "turbo3" => Some(tessari_chat_core::engines::CacheType::Turbo3),
        "turbo4" => Some(tessari_chat_core::engines::CacheType::Turbo4),
        "f16" => Some(tessari_chat_core::engines::CacheType::F16),
        _ => None,
    };
    Some(tessari_chat_ui::ModelLoadSettings {
        preset,
        context_k: record.context_k,
        gpu_layers,
        threads: record.threads,
        mlock: record.mlock,
        draft_model_path: record.draft_model_path,
        draft_max_tokens: record.draft_max_tokens,
        kv_cache: cache(&record.cache_k)?,
        flash_attn: record.flash_attn,
        ssd_spill: record.ssd_spill,
        moe_cache_mib: record.moe_cache_mib,
        experts_in_ram: record.experts_in_ram,
        dflash2: record.drafting == "dflash2",
    })
}

impl StorageStore {
    fn models_base_root(&self) -> PathBuf {
        self.discovery
            .tessari_root()
            .and_then(|p| p.parent().map(|b| b.to_path_buf()))
            .unwrap_or_else(tessari_chat_constants::models_dir::default_models_data_root)
    }

    fn effective_models_root(&self, setting: &str) -> PathBuf {
        tessari_chat_constants::models_dir::models_root(&self.models_base_root(), setting)
    }

    #[cfg(test)]
    pub(crate) fn debug_models_resolution_for_test(&self) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let cached = self
            .models_dir_setting
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let eff = self.effective_models_root(&cached);
        let skills = self
            .skill_dirs
            .first()
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        (
            eff,
            self.engines_root.clone(),
            skills,
            self.models_base_root(),
        )
    }

    fn stream_hf_download(
        &self,
        repo_id: &str,
        file: String,
        dest_dir: std::path::PathBuf,
    ) -> futures::stream::BoxStream<'static, std::result::Result<DownloadEvent, String>> {
        let stream = {
            let _runtime = tokio_runtime().enter();
            tessari_chat_infrastructure::hf::download_file(repo_id, &file, dest_dir)
        };
        use futures::StreamExt;
        stream
            .map(|event| {
                event.map(|progress| match progress {
                    tessari_chat_infrastructure::hf::DownloadProgress::Total(total) => {
                        DownloadEvent::Total { total }
                    }
                    tessari_chat_infrastructure::hf::DownloadProgress::Bytes(downloaded) => {
                        DownloadEvent::Progress { downloaded }
                    }
                    tessari_chat_infrastructure::hf::DownloadProgress::Finished(_) => {
                        DownloadEvent::Finished
                    }
                })
            })
            .boxed()
    }
}

#[async_trait::async_trait]
impl ChatStore for StorageStore {
    async fn server_snapshot(
        &self,
    ) -> std::result::Result<tessari_chat_ui::ServerSnapshot, String> {
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        let active = self.active.clone();
        bridge(async move {
            let cfg = crate::server_bridge::load_settings(&settings_service).await;
            let context_window = {
                let slot = active.read().await;
                slot.engine.as_ref().and_then(|e| e.context_window())
            };
            Ok(crate::server_bridge::build_snapshot(&mgr, &cfg, context_window).await)
        })
        .await
    }

    async fn server_start(
        &self,
        settings: tessari_chat_ui::ServerSettingsData,
    ) -> std::result::Result<tessari_chat_ui::ServerStatusData, String> {
        let cfg = crate::server_bridge::to_infra_settings(settings);
        cfg.validate().map_err(|e| e.to_string())?;
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        bridge(async move {
            settings_service
                .set("server_settings", &cfg)
                .await
                .map_err(|e| e.to_string())?;
            mgr.start(cfg)
                .await
                .map(crate::server_bridge::to_ui_status)
                .map_err(|e| e.to_string())
        })
        .await
    }

    async fn server_stop(&self) -> std::result::Result<tessari_chat_ui::ServerStatusData, String> {
        let mgr = self.server_manager.clone();
        bridge(async move {
            mgr.stop().await.map_err(|e| e.to_string())?;
            Ok(crate::server_bridge::to_ui_status(mgr.status().await))
        })
        .await
    }

    async fn server_save_settings(
        &self,
        settings: tessari_chat_ui::ServerSettingsData,
    ) -> std::result::Result<(), String> {
        let cfg = crate::server_bridge::to_infra_settings(settings);
        cfg.validate().map_err(|e| e.to_string())?;
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        bridge(async move {
            settings_service
                .set("server_settings", &cfg)
                .await
                .map_err(|e| e.to_string())?;
            if mgr.status().await.running {
                mgr.start(cfg).await.map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .await
    }

    async fn server_clear_activity(&self) -> std::result::Result<(), String> {
        self.server_manager.telemetry().clear();
        Ok(())
    }

    async fn server_integrations(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_ui::IntegrationToolDto>, String> {
        let (claude_dir, codex_dir) = crate::server_bridge::runtime_client_dirs();
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        bridge(async move {
            crate::server_bridge::integrations_with_dirs(
                &mgr,
                &settings_service,
                claude_dir,
                codex_dir,
            )
            .await
        })
        .await
    }

    async fn server_connect_tool(
        &self,
        tool_id: String,
        allow_foreign_override: bool,
    ) -> std::result::Result<tessari_chat_ui::ToolConnectOutcome, String> {
        let (claude_dir, codex_dir) = crate::server_bridge::runtime_client_dirs();
        let mgr = self.server_manager.clone();
        let settings_service = self.services.settings.clone();
        let active = self.active.clone();
        bridge(async move {
            crate::server_bridge::connect_tool_with_dirs(
                &mgr,
                &settings_service,
                &active,
                claude_dir,
                codex_dir,
                &tool_id,
                allow_foreign_override,
            )
            .await
        })
        .await
    }

    async fn server_disconnect_tool(&self, tool_id: String) -> std::result::Result<(), String> {
        let (claude_dir, codex_dir) = crate::server_bridge::runtime_client_dirs();
        bridge(async move {
            crate::server_bridge::disconnect_tool_with_dirs(claude_dir, codex_dir, &tool_id).await
        })
        .await
    }
    async fn mcp_list(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move { crate::mcp_bridge::load_ui_rows(&svc, &mgr).await }).await
    }

    async fn connect_enabled_mcp(&self) -> std::result::Result<(), String> {
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            mgr.connect_enabled().await.map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    async fn mcp_save(
        &self,
        form: tessari_chat_ui::McpFormDraft,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            let existing = match &form.editing_id {
                Some(id) => Some(
                    svc.get_record(id)
                        .await
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "mcp_servers.id: MCP server no longer exists".to_string())?,
                ),
                None => None,
            };
            let draft = crate::mcp_bridge::form_to_server_draft(&form, existing.as_ref())?;
            let enable_after = draft.enabled;
            let target_id = match &form.editing_id {
                Some(id) => {
                    svc.update(id, draft).await.map_err(|e| e.to_string())?;
                    id.clone()
                }
                None => svc.create(draft).await.map_err(|e| e.to_string())?.id,
            };
            if enable_after {
                mgr.healthcheck(&target_id)
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                let _ = mgr.close_server_session(&target_id).await;
            }
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }

    async fn mcp_delete(
        &self,
        server_id: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            mgr.remove_server(&server_id)
                .await
                .map_err(|e| e.to_string())?;
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }

    async fn mcp_import_json(
        &self,
        text: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move { crate::mcp_bridge::import_mcp_batch(&svc, &mgr, &text).await }).await
    }

    async fn mcp_set_enabled(
        &self,
        server_id: String,
        enabled: bool,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move {
            mgr.set_enabled(&server_id, enabled)
                .await
                .map_err(|e| e.to_string())?;
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }

    async fn mcp_cached_tool_names(
        &self,
        server_id: String,
    ) -> std::result::Result<Vec<String>, String> {
        let mgr = self.mcp_manager.clone();
        bridge(async move { Ok(mgr.cached_tool_names_for_server(&server_id)) }).await
    }

    async fn mcp_disabled_tools_map(
        &self,
    ) -> std::result::Result<
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
        String,
    > {
        let settings_svc = self.services.settings.clone();
        bridge(async move {
            Ok(crate::mcp_tool_prefs::load_tool_prefs(&settings_svc)
                .await
                .disabled)
        })
        .await
    }

    async fn mcp_set_tool_enabled(
        &self,
        server_id: String,
        tool_name: String,
        enabled: bool,
    ) -> std::result::Result<
        std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
        String,
    > {
        let settings_svc = self.services.settings.clone();
        bridge(async move {
            let mut prefs = crate::mcp_tool_prefs::load_tool_prefs(&settings_svc).await;
            prefs.set_tool_enabled(&server_id, &tool_name, enabled);
            crate::mcp_tool_prefs::save_tool_prefs(&settings_svc, &prefs).await?;
            Ok(prefs.disabled)
        })
        .await
    }

    async fn mcp_test(
        &self,
        target: tessari_chat_ui::McpTestTarget,
    ) -> std::result::Result<tessari_chat_ui::McpTestReport, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        bridge(async move { crate::mcp_bridge::run_mcp_test(&mgr, &svc, &target).await }).await
    }

    async fn mcp_sign_in_oauth(
        &self,
        server_id: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::McpServerRowData>, String> {
        let svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let opener = self.mcp_oauth_opener.clone();
        bridge(async move {
            mgr.sign_in_oauth(&server_id, |url| opener(url))
                .await
                .map_err(|e| e.to_string())?;
            crate::mcp_bridge::load_ui_rows(&svc, &mgr).await
        })
        .await
    }

    async fn load_chats(&self) -> std::result::Result<Vec<Chat>, String> {
        self.services
            .chats
            .list_chats()
            .await
            .map_err(|error| error.to_string())
    }

    async fn create_chat(
        &self,
        project_id: Option<tessari_chat_types::ProjectId>,
    ) -> std::result::Result<Chat, String> {
        self.services
            .chats
            .create_chat(None, project_id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn rename_chat(
        &self,
        chat_id: ChatId,
        title: String,
    ) -> std::result::Result<Chat, String> {
        self.services
            .chats
            .rename_chat(chat_id, title)
            .await
            .map_err(|error| error.to_string())
    }

    async fn load_projects(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_core::chats::ChatProject>, String> {
        self.services
            .chats
            .list_projects()
            .await
            .map_err(|error| error.to_string())
    }

    async fn create_project(
        &self,
        name: String,
    ) -> std::result::Result<tessari_chat_core::chats::ChatProject, String> {
        self.services
            .chats
            .create_project(Some(name))
            .await
            .map_err(|error| error.to_string())
    }

    async fn rename_project(
        &self,
        project_id: tessari_chat_types::ProjectId,
        name: String,
    ) -> std::result::Result<tessari_chat_core::chats::ChatProject, String> {
        self.services
            .chats
            .rename_project(project_id, name)
            .await
            .map_err(|error| error.to_string())
    }

    async fn delete_project(
        &self,
        project_id: tessari_chat_types::ProjectId,
    ) -> std::result::Result<(), String> {
        self.services
            .chats
            .delete_project(project_id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn search_catalog(
        &self,
        query: &str,
    ) -> std::result::Result<Vec<tessari_chat_ui::ModelSearchItem>, String> {
        self.search_catalog_author(None, query).await
    }

    async fn search_catalog_author(
        &self,
        author: Option<String>,
        query: &str,
    ) -> std::result::Result<Vec<tessari_chat_ui::ModelSearchItem>, String> {
        let query = query.to_string();
        bridge(async move {
            tessari_chat_infrastructure::hf::search_models_filtered(author.as_deref(), &query, 25)
                .await
                .map(|models| {
                    models
                        .into_iter()
                        .map(|model| tessari_chat_ui::ModelSearchItem {
                            repo_id: model.id,
                            downloads: model.downloads,
                            likes: model.likes,
                            last_modified: model.last_modified,
                        })
                        .collect()
                })
        })
        .await
    }

    async fn list_strata_catalog(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_ui::model_tabs::StrataCatalogRow>, String> {
        bridge(async move {
            let items =
                tessari_chat_infrastructure::engines::strata_python::fetch_strata_catalog().await?;
            Ok(items
                .into_iter()
                .map(|item| tessari_chat_ui::model_tabs::StrataCatalogRow {
                    family: item.family,
                    family_title: item.family_title,
                    model: item.model,
                    catalog_id: item.catalog_id,
                    about: item.about,
                    download_bytes: item.download_bytes,
                    ram_needed_gb: item.ram_needed_gb,
                    on_this_pc: item.on_this_pc,
                    installed: item.installed,
                })
                .collect())
        })
        .await
    }

    fn download_strata_model(
        &self,
        family: String,
        model: String,
        catalog_id: String,
        expected_total: u64,
    ) -> futures::stream::BoxStream<'static, std::result::Result<DownloadEvent, String>> {
        let cached_setting = self
            .models_dir_setting
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let root = self.effective_models_root(&cached_setting);
        let raw_folder = if catalog_id.trim().is_empty() {
            format!("{family}-{model}")
        } else {
            catalog_id
        };
        let folder = tessari_chat_infrastructure::engines::strata_catalog::safe_model_folder_name(
            &raw_folder,
        );
        let models_dir =
            tessari_chat_constants::models_dir::scoped_models_dir(&root, "strata").join(folder);
        let stream = {
            let _runtime = tokio_runtime().enter();
            tessari_chat_infrastructure::engines::strata_download_stream::download_strata_stream(
                &family,
                &model,
                models_dir,
                expected_total,
            )
        };
        use futures::StreamExt;
        stream
            .map(|event| {
                event.map(|progress| match progress {
                    tessari_chat_infrastructure::hf::DownloadProgress::Total(total) => {
                        DownloadEvent::Total { total }
                    }
                    tessari_chat_infrastructure::hf::DownloadProgress::Bytes(downloaded) => {
                        DownloadEvent::Progress { downloaded }
                    }
                    tessari_chat_infrastructure::hf::DownloadProgress::Finished(_) => {
                        DownloadEvent::Finished
                    }
                })
            })
            .boxed()
    }

    async fn catalog_files(
        &self,
        repo_id: &str,
    ) -> std::result::Result<Vec<tessari_chat_ui::CatalogFileInfo>, String> {
        let repo = repo_id.to_string();
        bridge(async move {
            tessari_chat_infrastructure::hf::list_model_files(&repo)
                .await
                .map(|files| {
                    files
                        .into_iter()
                        .map(|file| tessari_chat_ui::CatalogFileInfo {
                            name: file.name,
                            size_bytes: file.size_bytes,
                        })
                        .collect()
                })
        })
        .await
    }

    fn cancel_reply(&self) {
        self.reply_cancel
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    async fn resolve_tool_approval(&self, allowed: bool, remember_for_chat: bool) {
        StorageStore::resolve_tool_approval(self, allowed, remember_for_chat).await;
    }
    async fn resolve_user_question(&self, answers: Vec<tessari_chat_ui::UserQuestionAnswer>) {
        StorageStore::resolve_user_question(self, answers).await;
    }

    async fn load_skills(&self) -> std::result::Result<Vec<tessari_chat_ui::SkillItem>, String> {
        let skills = self.services.skills.clone();
        bridge(async move {
            let rows = skills.list().await.map_err(|error| error.to_string())?;
            Ok(rows.into_iter().map(to_skill_item).collect())
        })
        .await
    }

    async fn set_skill_enabled(
        &self,
        id: String,
        enabled: bool,
    ) -> std::result::Result<Vec<tessari_chat_ui::SkillItem>, String> {
        let skills = self.services.skills.clone();
        bridge(async move {
            skills
                .set_enabled(&id, enabled)
                .await
                .map_err(|error| error.to_string())?;
            let rows = skills.list().await.map_err(|error| error.to_string())?;
            Ok(rows.into_iter().map(to_skill_item).collect())
        })
        .await
    }

    async fn refresh_skills(&self) -> std::result::Result<Vec<tessari_chat_ui::SkillItem>, String> {
        let skills = self.services.skills.clone();
        let dirs = self.skill_dirs.clone();
        let plugins = self.plugins_service.clone();
        bridge(async move { refresh_skills_inner(skills, dirs, plugins).await }).await
    }

    /// Reads a registered skill's SKILL.md by (case-insensitive) name for
    /// the `/{skill}` composer command.
    async fn skill_markdown(&self, name: String) -> std::result::Result<(String, String), String> {
        let skills = self.services.skills.clone();
        bridge(async move {
            let rows = skills.list().await.map_err(|error| error.to_string())?;
            let row = rows
                .into_iter()
                .find(|row| row.name.eq_ignore_ascii_case(name.trim()))
                .ok_or_else(|| format!("unknown skill: {name}"))?;
            skill_markdown_gate(&row.name, row.enabled)?;
            let file = std::path::Path::new(&row.path).join("SKILL.md");
            let text = std::fs::read_to_string(&file)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            Ok((row.name, text))
        })
        .await
    }

    /// Persists a loaded skill as a system message so it applies to the
    /// whole conversation (the `/{skill}` command without arguments).
    async fn inject_skill(
        &self,
        chat_id: ChatId,
        name: String,
        content: String,
    ) -> std::result::Result<tessari_chat_core::chats::Chat, String> {
        let chats = self.services.chats.clone();
        bridge(async move {
            chats
                .append_message(
                    chat_id,
                    Role::System,
                    format!("\u{2b21} [skill {name}]\n{content}"),
                    Vec::new(),
                )
                .await
                .map_err(|error| error.to_string())?;
            chats
                .get_chat(chat_id)
                .await
                .map_err(|error| error.to_string())
        })
        .await
    }

    async fn import_skill(
        &self,
        file: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::SkillItem>, String> {
        let skills = self.services.skills.clone();
        let dirs = self.skill_dirs.clone();
        let installed = self.installed_skills_dir()?;
        let plugins = self.plugins_service.clone();
        bridge(async move {
            tessari_chat_infrastructure::skills::import_skill_file(
                std::path::Path::new(&file),
                &installed,
            )?;
            refresh_skills_inner(skills, dirs, plugins).await
        })
        .await
    }

    async fn register_custom_skill(
        &self,
        folder: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::SkillItem>, String> {
        let skills = self.services.skills.clone();
        let dirs = self.skill_dirs.clone();
        let plugins = self.plugins_service.clone();
        bridge(async move {
            let skill_md = std::path::Path::new(&folder).join("SKILL.md");
            let text = std::fs::read_to_string(&skill_md)
                .map_err(|error| format!("SKILL.md not readable in {folder}: {error}"))?;
            let meta = tessari_chat_infrastructure::skills::parse_skill_md(&text);
            skills
                .register_custom(meta.name, meta.description, folder)
                .await
                .map_err(|error| error.to_string())?;
            refresh_skills_inner(skills, dirs, plugins).await
        })
        .await
    }

    async fn load_engines(&self) -> std::result::Result<Vec<tessari_chat_ui::EngineItem>, String> {
        let engines = self.services.engines.clone();
        bridge(async move { engines.list().await.map_err(|error| error.to_string()) })
            .await
            .map(|rows| rows.into_iter().map(to_engine_item).collect())
    }

    async fn load_plugins(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_ui::plugin_state::PluginItem>, String> {
        self.load_plugin_overview().await.map(|o| o.plugins)
    }

    async fn load_plugin_overview(
        &self,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Ok(tessari_chat_ui::plugin_state::PluginOverviewData::default());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            crate::plugin_overview::build_overview(&svc, &settings, &root, Some(&skills)).await
        })
        .await
    }

    async fn scan_plugins(
        &self,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            crate::plugin_install::scan_plugins_home(&svc, &root).await?;
            crate::plugin_sync::sync_plugin_components(
                &svc, &skills, &settings, &mcp_svc, &mgr, &root,
            )
            .await
        })
        .await
    }

    async fn sync_plugins_and_skills(
        &self,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Ok(tessari_chat_ui::plugin_state::PluginOverviewData::default());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            crate::plugin_sync::sync_plugin_components(
                &svc, &skills, &settings, &mcp_svc, &mgr, &root,
            )
            .await
        })
        .await
    }

    async fn install_plugin_folder(
        &self,
        path: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op =
                crate::plugin_install::install_folder_copy(&svc, &settings, &root, &path).await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn install_plugin_git(
        &self,
        url: String,
        reference: Option<String>,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op = crate::plugin_install::install_plugin_git(
                &svc,
                &settings,
                &root,
                &url,
                reference.as_deref(),
            )
            .await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn register_external_plugin(
        &self,
        path: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op = crate::plugin_install::register_external_plugin(&svc, &settings, &root, &path)
                .await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn set_plugin_enabled(
        &self,
        id: String,
        enabled: bool,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op =
                crate::plugin_install::set_plugin_enabled(&svc, &settings, &root, &id, enabled)
                    .await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn remove_plugin(
        &self,
        id: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op = crate::plugin_install::remove_plugin(&svc, &settings, &root, &id).await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn update_plugin_git(
        &self,
        id: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op = crate::plugin_install::update_plugin_git(&svc, &settings, &root, &id).await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn add_marketplace(
        &self,
        source: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            crate::plugin_marketplace::add_marketplace(&svc, &settings, &root, &source).await
        })
        .await
    }

    async fn update_marketplace(
        &self,
        name: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            crate::plugin_marketplace::update_marketplace(&svc, &settings, &root, &name).await
        })
        .await
    }

    async fn remove_marketplace(
        &self,
        name: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            crate::plugin_marketplace::remove_marketplace(&svc, &settings, &root, &name).await
        })
        .await
    }

    async fn install_marketplace_entry(
        &self,
        marketplace_name: String,
        entry_name: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op = crate::plugin_marketplace::install_marketplace_entry(
                &svc,
                &settings,
                &root,
                &marketplace_name,
                &entry_name,
            )
            .await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn set_plugin_command_trust(
        &self,
        id: String,
        trust: bool,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op =
                crate::plugin_install::set_plugin_command_trust(&svc, &settings, &root, &id, trust)
                    .await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn apply_plugin_capability_update(
        &self,
        id: String,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            let op =
                crate::plugin_install::apply_plugin_capability_update(&svc, &settings, &root, &id)
                    .await;
            crate::plugin_sync::after_plugin_op(&svc, &skills, &settings, &mcp_svc, &mgr, &root, op)
                .await
        })
        .await
    }

    async fn render_plugin_command(
        &self,
        name: String,
        args: String,
    ) -> std::result::Result<String, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            crate::plugin_sync::render_active_command(&svc, &root, &name, &args).await
        })
        .await
    }

    async fn set_plugin_hook_item_enabled(
        &self,
        plugin_id: String,
        rule_key: String,
        enabled: bool,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            svc.set_hook_disabled(&plugin_id, &rule_key, !enabled)
                .await
                .map_err(|e| e.to_string())?;
            crate::plugin_sync::sync_plugin_components(
                &svc, &skills, &settings, &mcp_svc, &mgr, &root,
            )
            .await
        })
        .await
    }

    async fn set_plugin_command_item_enabled(
        &self,
        plugin_id: String,
        entry_key: String,
        enabled: bool,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            svc.set_command_hook_disabled(&plugin_id, &entry_key, !enabled)
                .await
                .map_err(|e| e.to_string())?;
            crate::plugin_sync::sync_plugin_components(
                &svc, &skills, &settings, &mcp_svc, &mgr, &root,
            )
            .await
        })
        .await
    }

    async fn set_plugin_mcp_item_enabled(
        &self,
        plugin_id: String,
        server_key: String,
        enabled: bool,
    ) -> std::result::Result<tessari_chat_ui::plugin_state::PluginOverviewData, String> {
        let Some(svc) = self.plugins_service.clone() else {
            return Err("plugin registry unavailable".to_string());
        };
        let settings = self.services.settings.clone();
        let skills = self.services.skills.clone();
        let mcp_svc = self.services.mcp_servers.clone();
        let mgr = self.mcp_manager.clone();
        let root = self.plugins_root.clone();
        crate::runtime::bridge(async move {
            svc.set_mcp_disabled(&plugin_id, &server_key, !enabled)
                .await
                .map_err(|e| e.to_string())?;
            crate::plugin_sync::sync_plugin_components(
                &svc, &skills, &settings, &mcp_svc, &mgr, &root,
            )
            .await
        })
        .await
    }

    async fn load_app_settings(&self) -> tessari_chat_ui::AppSettings {
        let loaded: tessari_chat_ui::AppSettings = self
            .services
            .settings
            .get("app_settings")
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        if let Ok(mut guard) = self.models_dir_setting.write() {
            *guard = loaded.models_dir.clone();
        }
        loaded
    }

    async fn save_app_settings(
        &self,
        settings: &tessari_chat_ui::AppSettings,
    ) -> std::result::Result<(), String> {
        self.services
            .settings
            .set("app_settings", settings)
            .await
            .map_err(|error| error.to_string())?;
        if let Ok(mut guard) = self.models_dir_setting.write() {
            *guard = settings.models_dir.clone();
        }
        Ok(())
    }

    async fn models_dir_apply(&self, candidate: String) -> std::result::Result<String, String> {
        let normalized = tessari_chat_constants::models_dir::validate_models_dir_input(&candidate)?;
        if !normalized.is_empty() {
            let dir = PathBuf::from(&normalized);
            bridge(async move {
                match tokio::fs::metadata(&dir).await {
                    Ok(meta) if !meta.is_dir() => {
                        return Err(format!(
                            "Models folder is not a directory: {}",
                            dir.display()
                        ));
                    }
                    Ok(_) => {}
                    Err(_) => {
                        tokio::fs::create_dir_all(&dir).await.map_err(|e| {
                            format!("Cannot create models folder {}: {e}", dir.display())
                        })?;
                    }
                }
                let probe = dir.join(format!(
                    ".tessari-md-write-probe-{}",
                    tessari_chat_types::ChatId::new()
                ));
                match tokio::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&probe)
                    .await
                {
                    Ok(file) => {
                        drop(file);
                        let _ = tokio::fs::remove_file(&probe).await;
                    }
                    Err(e) => {
                        return Err(format!(
                            "Models folder is not writable {}: {e}",
                            dir.display()
                        ));
                    }
                }
                Ok(())
            })
            .await?;
        }
        let mut settings = self.load_app_settings().await;
        settings.models_dir = normalized.clone();
        self.save_app_settings(&settings).await?;
        Ok(normalized)
    }

    async fn list_engine_releases(&self) -> std::result::Result<Vec<(String, u64)>, String> {
        bridge(async move {
            tessari_chat_infrastructure::engines::list_releases(5)
                .await
                .map(|releases| {
                    releases
                        .into_iter()
                        .map(|release| (release.tag, release.asset_size / 1_048_576))
                        .collect()
                })
                .map_err(|error| error.to_string())
        })
        .await
    }

    async fn install_engine(
        &self,
        tag: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::EngineItem>, String> {
        let engines = self.services.engines.clone();
        let engines_root = self.engines_root.clone();
        bridge(async move {
            let release = tessari_chat_infrastructure::engines::latest_release()
                .await
                .map_err(|error| error.to_string())?
                .filter(|release| tag.is_empty() || release.tag == tag)
                .ok_or_else(|| format!("no installable llama.cpp build found for tag {tag}"))?;
            let installed =
                tessari_chat_infrastructure::engines::install_llamacpp(&release, &engines_root)
                    .await
                    .map_err(|error| error.to_string())?;
            let previous = engines
                .get("llama.cpp")
                .await
                .map_err(|error| error.to_string())?;
            engines
                .register(
                    "llama.cpp".to_string(),
                    tessari_chat_storage::engines::EngineKind::Language,
                    installed.tag.clone(),
                    installed.install_path.to_string_lossy().into_owned(),
                    release.asset_url.clone(),
                )
                .await
                .map_err(|error| error.to_string())?;
            // The new build smoke-ran: only now drop the previous install.
            if let Some(previous) = previous {
                if previous.install_path != installed.install_path {
                    let old = std::path::PathBuf::from(&previous.install_path);
                    if old.exists() {
                        tessari_chat_infrastructure::engines::remove_install(&old)
                            .await
                            .map_err(|error| error.to_string())?;
                    }
                }
            }
            engines.list().await.map_err(|error| error.to_string())
        })
        .await
        .map(|rows| rows.into_iter().map(to_engine_item).collect())
    }

    async fn remove_engine(
        &self,
        id: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::EngineItem>, String> {
        let engines = self.services.engines.clone();
        bridge(async move {
            if let Some(record) = engines.get(&id).await.map_err(|error| error.to_string())? {
                let path = std::path::PathBuf::from(&record.install_path);
                if path.exists() {
                    tessari_chat_infrastructure::engines::remove_install(&path)
                        .await
                        .map_err(|error| error.to_string())?;
                }
            }
            engines
                .remove(&id)
                .await
                .map_err(|error| error.to_string())?;
            engines.list().await.map_err(|error| error.to_string())
        })
        .await
        .map(|rows| rows.into_iter().map(to_engine_item).collect())
    }

    /// Installs (or updates) a manifest-driven engine provider —
    /// `turboquant`, `prism` or `atomic-engine` (research/2026-12-23
    /// -atomic-chat-engines.md) — and returns the refreshed registry.
    async fn install_provider_engine(
        &self,
        id: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::EngineItem>, String> {
        let engines = self.services.engines.clone();
        let engines_root = self.engines_root.clone();
        bridge(async move {
            let release = tessari_chat_infrastructure::engines::manifest::provider_release(&id)
                .await
                .map_err(|error| error.to_string())?;
            let installed =
                tessari_chat_infrastructure::engines::manifest::install_manifest_engine(
                    &id,
                    &release,
                    &engines_root,
                )
                .await
                .map_err(|error| error.to_string())?;
            let previous = engines.get(&id).await.map_err(|error| error.to_string())?;
            engines
                .register(
                    id,
                    tessari_chat_storage::engines::EngineKind::Language,
                    installed.tag.clone(),
                    installed.install_path.to_string_lossy().into_owned(),
                    release.asset_url.clone(),
                )
                .await
                .map_err(|error| error.to_string())?;
            // The new build smoke-ran: only now drop the previous install.
            if let Some(previous) = previous {
                if previous.install_path != installed.install_path {
                    let old = std::path::PathBuf::from(&previous.install_path);
                    if old.exists() {
                        tessari_chat_infrastructure::engines::remove_install(&old)
                            .await
                            .map_err(|error| error.to_string())?;
                    }
                }
            }
            engines.list().await.map_err(|error| error.to_string())
        })
        .await
        .map(|rows| rows.into_iter().map(to_engine_item).collect())
    }

    /// The newest installable version of a manifest provider — the label the
    /// Engines page shows next to its Install button.
    async fn provider_latest_tag(&self, id: String) -> std::result::Result<String, String> {
        bridge(async move {
            tessari_chat_infrastructure::engines::manifest::provider_release(&id)
                .await
                .map(|release| release.tag)
                .map_err(|error| error.to_string())
        })
        .await
    }

    /// Installs the MLX runtime (`mlx-lm`, user site) so the MLX sidecar
    /// engine can spawn `mlx_lm.server`; returns the refreshed registry.
    async fn install_mlx(&self) -> std::result::Result<Vec<tessari_chat_ui::EngineItem>, String> {
        let engines = self.services.engines.clone();
        bridge(async move {
            let status = tokio::process::Command::new("python3")
                .args(["-m", "pip", "install", "--user", "-U", "mlx-lm"])
                .status()
                .await
                .map_err(|error| format!("pip launch: {error}"))?;
            if !status.success() {
                return Err(format!("pip install mlx-lm exited with {status}"));
            }
            let version = tokio::process::Command::new("python3")
                .args([
                    "-c",
                    "import importlib.metadata as m; print(m.version('mlx-lm'))",
                ])
                .output()
                .await
                .map_err(|error| format!("mlx-lm version probe: {error}"))?;
            let version = String::from_utf8_lossy(&version.stdout).trim().to_string();
            if version.is_empty() {
                return Err("mlx-lm installed but its version did not probe".to_string());
            }
            engines
                .register(
                    "mlx".to_string(),
                    tessari_chat_storage::engines::EngineKind::Language,
                    format!("mlx-lm {version}"),
                    String::new(),
                    "pip (python3 -m pip install --user mlx-lm)".to_string(),
                )
                .await
                .map_err(|error| error.to_string())?;
            engines.list().await.map_err(|error| error.to_string())
        })
        .await
        .map(|rows| rows.into_iter().map(to_engine_item).collect())
    }

    async fn save_remote_engine(
        &self,
        id: String,
        url: String,
        model: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::EngineItem>, String> {
        let engines = self.services.engines.clone();
        bridge(async move {
            engines
                .register(
                    id,
                    tessari_chat_storage::engines::EngineKind::Remote,
                    model,
                    String::new(),
                    url,
                )
                .await
                .map_err(|error| error.to_string())?;
            engines.list().await.map_err(|error| error.to_string())
        })
        .await
        .map(|rows| rows.into_iter().map(to_engine_item).collect())
    }

    async fn connect_remote_engine(&self, id: String) -> std::result::Result<String, String> {
        let record = self
            .services
            .engines
            .get(&id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("engine not found: {id}"))?;
        let active = self.active.clone();
        let model = record.version.clone();
        bridge(async move {
            let engine = tessari_chat_infrastructure::engines::OpenAiCompatibleEngine::new(
                EngineId::new("remote"),
                record.source_url.clone(),
                model.clone(),
            )
            .map_err(|error| error.to_string())?;
            let mut slot = active.write().await;
            slot.engine = Some(Arc::new(engine));
            slot.id = EngineId::new("remote");
            slot.label = model.clone();
            Ok(model)
        })
        .await
    }

    async fn load_model_settings(
        &self,
        path: String,
    ) -> std::result::Result<Option<tessari_chat_ui::ModelLoadSettings>, String> {
        let record = self
            .services
            .model_settings
            .get(&path)
            .await
            .map_err(|error| error.to_string())?;
        Ok(record.and_then(settings_from_record))
    }

    async fn save_model_settings(
        &self,
        path: String,
        settings: tessari_chat_ui::ModelLoadSettings,
    ) -> std::result::Result<(), String> {
        let mut record = record_from_settings(&settings);
        record.model_path = path;
        self.services
            .model_settings
            .save(&record)
            .await
            .map_err(|error| error.to_string())
    }

    fn download_model(
        &self,
        repo_id: &str,
        file: String,
    ) -> futures::stream::BoxStream<'static, std::result::Result<DownloadEvent, String>> {
        let cached_setting = self
            .models_dir_setting
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let root = self.effective_models_root(&cached_setting);
        let dest_dir = tessari_chat_constants::models_dir::scoped_models_dir(&root, "");
        self.stream_hf_download(repo_id, file, dest_dir)
    }

    fn download_tessari_ai_model(
        &self,
        repo_id: &str,
        file: String,
    ) -> futures::stream::BoxStream<'static, std::result::Result<DownloadEvent, String>> {
        let cached_setting = self
            .models_dir_setting
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let root = self.effective_models_root(&cached_setting);
        let repo_name = repo_id.rsplit('/').next().unwrap_or(repo_id);
        let folder =
            tessari_chat_infrastructure::engines::strata_catalog::safe_model_folder_name(repo_name);
        let dest_dir =
            tessari_chat_constants::models_dir::scoped_models_dir(&root, "tessari.ai").join(folder);
        self.stream_hf_download(repo_id, file, dest_dir)
    }

    async fn append_user_message(
        &self,
        chat_id: ChatId,
        content: String,
        attachments: Vec<String>,
    ) -> std::result::Result<Chat, String> {
        self.services
            .chats
            .append_message(chat_id, Role::User, content, attachments)
            .await
            .map_err(|error| error.to_string())?;
        self.services
            .chats
            .get_chat(chat_id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn set_chat_working_dir(
        &self,
        chat_id: ChatId,
        working_dir: String,
    ) -> std::result::Result<Chat, String> {
        self.services
            .chats
            .set_chat_working_dir(chat_id, working_dir)
            .await
            .map_err(|error| error.to_string())
    }
    async fn set_chat_worktree_binding(
        &self,
        chat_id: ChatId,
        strategy: tessari_chat_core::chats::ExecutionStrategy,
        worktree_dir: Option<String>,
    ) -> std::result::Result<Chat, String> {
        self.services
            .chats
            .set_chat_worktree_binding(chat_id, strategy, worktree_dir)
            .await
            .map_err(|error| error.to_string())
    }

    async fn set_chat_remote_target(
        &self,
        chat_id: ChatId,
        target: Option<tessari_chat_types::RemoteTarget>,
    ) -> std::result::Result<Chat, String> {
        self.services
            .chats
            .set_chat_remote_target(chat_id, target)
            .await
            .map_err(|error| error.to_string())
    }

    async fn list_ssh_hosts(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_types::SshHost>, String> {
        let svc = self
            .ssh_hosts
            .clone()
            .ok_or_else(|| "SSH host registry is unavailable".to_string())?;
        svc.list().await.map_err(|error| error.to_string())
    }

    async fn preview_ssh_config_hosts(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_types::SshConfigCandidate>, String> {
        let path = self
            .ssh_config_path
            .clone()
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|home| home.join(".ssh").join("config"))
            })
            .ok_or_else(|| "Home directory is not available to read ~/.ssh/config".to_string())?;
        bridge(async move {
            let joined = tokio::task::spawn_blocking(move || {
                tessari_chat_infrastructure::ssh_config::read_ssh_config_hosts(&path)
            })
            .await
            .map_err(|error| format!("ssh config read task failed: {error}"))?;
            joined.map_err(|error| format!("Could not read ~/.ssh/config: {error}"))
        })
        .await
    }

    async fn add_ssh_host_manual(
        &self,
        draft: tessari_chat_types::SshHostDraft,
    ) -> std::result::Result<tessari_chat_types::SshHost, String> {
        let svc = self
            .ssh_hosts
            .clone()
            .ok_or_else(|| "SSH host registry is unavailable".to_string())?;
        svc.add_host(draft).await.map_err(|error| error.to_string())
    }

    async fn import_ssh_config_candidate(
        &self,
        candidate: tessari_chat_types::SshConfigCandidate,
    ) -> std::result::Result<tessari_chat_types::SshHost, String> {
        let svc = self
            .ssh_hosts
            .clone()
            .ok_or_else(|| "SSH host registry is unavailable".to_string())?;
        svc.import_candidate(&candidate)
            .await
            .map_err(|error| error.to_string())
    }

    async fn delete_ssh_host(&self, id: String) -> std::result::Result<(), String> {
        let svc = self
            .ssh_hosts
            .clone()
            .ok_or_else(|| "SSH host registry is unavailable".to_string())?;
        svc.delete_host(&id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn test_ssh_host_connection(&self, id: String) -> std::result::Result<(), String> {
        let svc = self
            .ssh_hosts
            .clone()
            .ok_or_else(|| "SSH host registry is unavailable".to_string())?;
        let host = svc
            .get(&id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "SSH host not found in registry".to_string())?;
        let transport = self.ssh_transport.clone();
        bridge(async move {
            transport
                .run_ssh_command(&host, "/", "true")
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
        .await
    }

    async fn list_remote_folder_entries(
        &self,
        host_id: String,
        remote_dir: String,
    ) -> std::result::Result<Vec<String>, String> {
        tessari_chat_types::validate_remote_target_dir(&remote_dir).map_err(|e| e.to_string())?;
        let svc = self
            .ssh_hosts
            .clone()
            .ok_or_else(|| "SSH host registry is unavailable".to_string())?;
        let host = svc
            .get(&host_id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "SSH host not found in registry".to_string())?;
        let transport = self.ssh_transport.clone();
        bridge(async move {
            transport
                .list_remote_dir(&host, &remote_dir)
                .await
                .map_err(|error| error.to_string())
        })
        .await
    }

    async fn inspect_chat_git_worktree(
        &self,
        chat_id: ChatId,
    ) -> std::result::Result<bool, String> {
        let chats = self.services.chats.clone();
        bridge(async move {
            let chat = chats
                .get_chat(chat_id)
                .await
                .map_err(|error| error.to_string())?;
            let Some(dir) = chat.working_dir() else {
                return Ok(false);
            };
            let svc = tessari_chat_infrastructure::git_worktree::GitWorktreeService::new(
                std::path::PathBuf::from("worktrees"),
            );
            Ok(svc.is_git_work_tree(std::path::Path::new(dir)).await)
        })
        .await
    }

    async fn ensure_chat_worktree(&self, chat_id: ChatId) -> std::result::Result<Chat, String> {
        let chats = self.services.chats.clone();
        let engines_root = self.engines_root.clone();
        bridge(async move {
            let chat = chats
                .get_chat(chat_id)
                .await
                .map_err(|error| error.to_string())?;
            let Some(project_dir) = chat.working_dir().map(std::path::PathBuf::from) else {
                return Err("Select a project folder before choosing Worktree. Use Working folder to pick a Git repository.".to_string());
            };
            let data_root = engines_root
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| engines_root.clone());
            let svc = tessari_chat_infrastructure::git_worktree::GitWorktreeService::new(
                data_root.join("worktrees"),
            );
            match svc.ensure_worktree(chat_id, &project_dir).await {
                Ok(outcome) => chats
                    .set_chat_worktree_binding(
                        chat_id,
                        tessari_chat_core::chats::ExecutionStrategy::Worktree,
                        Some(outcome.dir.to_string_lossy().into_owned()),
                    )
                    .await
                    .map_err(|error| error.to_string()),
                Err(err) => Err(format!(
                    "Could not create Git worktree: {err}. Check the project Git state and try again."
                )),
            }
        })
        .await
    }

    async fn engine_label(&self) -> String {
        self.active.read().await.label.clone()
    }

    async fn context_window(&self) -> Option<u64> {
        let active = self.active.read().await;
        active
            .engine
            .as_ref()
            .and_then(|engine| engine.context_window())
    }

    async fn discover_models(&self) -> std::result::Result<Vec<ModelListItem>, String> {
        // Settings of models that no longer exist on disk are dropped here
        // (periodic prune, cheap: one list plus per-row existence checks).
        let _ = self.services.model_settings.prune_missing().await;
        // Weights that belong to a Strata run config. The disk scan would
        // list them as standalone GGUF models next to the `strata://`
        // entries (the same model twice, under two names) — the run config
        // IS the model, like in the Strata app, so the raw files are hidden.
        let managed = tessari_chat_infrastructure::engines::strata_models::managed_model_dirs();
        let loaded_settings = self.load_app_settings().await;
        let scan_root = self.effective_models_root(&loaded_settings.models_dir);
        let scan_discovery = self.discovery.with_models_root_path(scan_root);
        let mut items: Vec<ModelListItem> = scan_discovery
            .scan()
            .into_iter()
            .filter(|model| {
                // Sidecars of a Strata model set (drafter, mmproj, PLE,
                // MTP/vision packs, `.done` markers) are not models.
                !tessari_chat_infrastructure::engines::strata_models::is_strata_sidecar(
                    model
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default(),
                ) && !managed.iter().any(|dir| model.path.starts_with(dir))
            })
            .map(|model| ModelListItem {
                name: model.name,
                path: model.path.to_string_lossy().into_owned(),
                size_bytes: model.size_bytes,
                source: model.source.as_str(),
                publisher: model.publisher,
                engine: match route_load(&model.path) {
                    Ok(LoadRoute::LlamaCpp) => "llama.cpp",
                    Ok(LoadRoute::Mlx) => "MLX",
                    Ok(LoadRoute::Strata) => "Strata",
                    Err(_) => "unknown",
                },
            })
            .collect();
        // Installed Strata models: `strata models list` names ONE entry per
        // model (the run config) — the same view the Strata app shows,
        // launched with all its sidecars and tuning via `strata launch`.
        // The subprocess needs the tokio reactor; `discover_models` runs on
        // the GPUI executor, so the call is bridged onto the shared runtime
        // (an unbridged `tokio::process` here panicked with "no reactor
        // running" and aborted the app at startup).
        if let Some(binary) = tessari_chat_infrastructure::engines::resolve_strata() {
            let disk_map = bridge(async {
                Ok::<_, String>(
                    tessari_chat_infrastructure::engines::strata_python::fetch_strata_installed_disk_bytes()
                        .await,
                )
            })
            .await
            .unwrap_or_default();
            let listing = bridge(async move {
                let output = tokio::process::Command::new(&binary)
                    .args(["models", "list"])
                    .output()
                    .await
                    .map_err(|error| error.to_string())?;
                if !output.status.success() {
                    return Err(format!("strata models list exited with {}", output.status));
                }
                Ok::<_, String>(String::from_utf8_lossy(&output.stdout).into_owned())
            })
            .await;
            if let Ok(stdout) = listing {
                for model in
                    tessari_chat_infrastructure::engines::strata_models::parse_models_list(&stdout)
                {
                    let size_bytes = disk_map
                        .get(&model.name)
                        .copied()
                        .filter(|bytes| *bytes > 0)
                        .unwrap_or_else(|| {
                            tessari_chat_infrastructure::engines::strata_models::install_config(
                                &model.name,
                            )
                            .and_then(|path| std::fs::read_to_string(path).ok())
                            .map(|text| {
                                tessari_chat_infrastructure::engines::strata_catalog::fallback_config_size_bytes(
                                    &text,
                                )
                            })
                            .unwrap_or(0)
                        });
                    items.push(ModelListItem {
                        name: model.name.clone(),
                        path: format!("strata://{}", model.size),
                        size_bytes,
                        source: "strata",
                        publisher: None,
                        engine: "Strata",
                    });
                }
            }
        }
        // Name first; for equal names the run-config entry leads so the
        // dedup below keeps it and drops the raw-weights row.
        items.sort_by(|a, b| {
            a.name.cmp(&b.name).then_with(|| {
                b.path
                    .starts_with("strata://")
                    .cmp(&a.path.starts_with("strata://"))
            })
        });
        // A Strata model and its on-disk weights can share a display name;
        // the run-config entry wins, the raw file row drops.
        items.dedup_by(|a, b| {
            a.name == b.name && (a.path.starts_with("strata://") || b.path.starts_with("strata://"))
        });
        items.dedup_by(|a, b| a.path == b.path);
        Ok(items)
    }

    async fn delete_model(&self, path: String) -> std::result::Result<(), String> {
        // A single local file unlink; fast enough to run inline like the
        // other storage-service calls (no engine bridging needed). The saved
        // launch settings go with it.
        std::fs::remove_file(std::path::PathBuf::from(&path)).map_err(|error| error.to_string())?;
        self.services
            .model_settings
            .remove(&path)
            .await
            .map_err(|error| error.to_string())
    }

    async fn load_model(
        &self,
        path: String,
        preset: LoadPreset,
        context_tokens: u64,
        accelerators: tessari_chat_ui::views::Accelerators,
    ) -> std::result::Result<String, String> {
        // The launch (child process + health wait) needs the tokio runtime;
        // the caller is the GPUI executor, so the work is bridged.
        let active = self.active.clone();
        let engines_root = self.engines_root.clone();
        let engines_service = self.services.engines.clone();
        let settings_service = self.services.settings.clone();
        let event_log = self.event_log.clone();
        let log_file = self.log_file.clone();
        bridge(async move {
            let route = route_load(std::path::Path::new(&path))?;
            let port: u16 = std::env::var("TESSARI_CHAT_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(47931);
            let label = path
                .strip_prefix("strata://")
                .map(str::to_string)
                .or_else(|| {
                    PathBuf::from(&path)
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "model".to_string());
            match route {
                LoadRoute::LlamaCpp => {
                    // Candidate llama-server builds in priority order: the
                    // user's preferred provider, then stock llama.cpp, then
                    // the other llama-server-compatible providers, then the
                    // dev fallback bundle. A model the first build cannot
                    // load — e.g. a Bonsai GGUF (Ternary-Bonsai quant) that
                    // only Prism understands, which the user hit on Atomic's
                    // build — falls through to the next candidate instead of
                    // failing the whole launch.
                    let preferred = settings_service
                        .get::<tessari_chat_ui::AppSettings>("app_settings")
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                        .gguf_engine;
                    let turbo_kv = accelerators.kv_cache.is_turbo();
                    let provider_ids =
                        tessari_chat_infrastructure::engines::manifest::llama_candidate_provider_ids(
                            turbo_kv, &preferred,
                        );
                    let mut candidates: Vec<PathBuf> = Vec::new();
                    for id in &provider_ids {
                        if id.is_empty() {
                            continue;
                        }
                        if let Some(binary) = newest_registry_binary(&engines_root, id) {
                            if !candidates.contains(&binary) {
                                candidates.push(binary);
                            }
                        }
                    }
                    if !turbo_kv {
                        if let Some(fallback) = llama_server_binary() {
                            if !candidates.contains(&fallback) {
                                candidates.push(fallback);
                            }
                        }
                    }
                    // Turbo KV needs the TurboQuant binary up front: stock and
                    // Prism builds reject turbo3/turbo4 after a slow start.
                    if turbo_kv && candidates.is_empty() {
                        record_event(
                            &event_log,
                            &log_file,
                            "load",
                            "auto-installing turboquant: turbo KV cache chip requested",
                        );
                        let release =
                            tessari_chat_infrastructure::engines::manifest::turboquant_release()
                                .await
                                .map_err(|error| error.to_string())?;
                        let installed =
                            tessari_chat_infrastructure::engines::manifest::install_manifest_engine(
                                "turboquant", &release, &engines_root,
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        engines_service
                            .register(
                                "turboquant".to_string(),
                                tessari_chat_storage::engines::EngineKind::Language,
                                installed.tag.clone(),
                                installed.install_path.to_string_lossy().into_owned(),
                                release.asset_url.clone(),
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        candidates.push(
                            installed.install_path.join("bin").join(
                                tessari_chat_infrastructure::engines::server_binary_name(),
                            ),
                        );
                    }
                    if candidates.is_empty() && !turbo_kv {
                        // Nothing installed anywhere: the newest known
                        // prebuilt stock llama.cpp is installed automatically.
                        let release =
                            tessari_chat_infrastructure::engines::latest_release()
                                .await
                                .map_err(|error| error.to_string())?
                                .ok_or_else(|| {
                                    "no prebuilt llama.cpp build for this platform".to_string()
                                })?;
                        let installed =
                            tessari_chat_infrastructure::engines::install_llamacpp(
                                &release,
                                &engines_root,
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        engines_service
                            .register(
                                "llama.cpp".to_string(),
                                tessari_chat_storage::engines::EngineKind::Language,
                                installed.tag.clone(),
                                installed.install_path.to_string_lossy().into_owned(),
                                release.asset_url.clone(),
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        candidates.push(
                            installed.install_path.join("bin").join(
                                tessari_chat_infrastructure::engines::server_binary_name(),
                            ),
                        );
                    }
                    // The drafter rides the same launch; a missing file fails
                    // here rather than inside the server start.
                    if let Some(drafter) = &accelerators.drafter {
                        if !PathBuf::from(&drafter.model).exists() {
                            return Err("draft model file does not exist".to_string());
                        }
                    }
                    let build_engine = |binary: &PathBuf| {
                        let mut placement = match preset {
                            LoadPreset::Balanced => {
                                tessari_chat_core::engines::MemoryPlacement::balanced()
                            }
                            LoadPreset::FullPerformance => {
                                tessari_chat_core::engines::MemoryPlacement::full_performance()
                            }
                            LoadPreset::LeaveRoom => {
                                tessari_chat_core::engines::MemoryPlacement::leave_room_for_my_work()
                            }
                        };
                        placement.context_tokens = u32::try_from(context_tokens / 1024)
                            .map(|k| k.saturating_mul(1024))
                            .unwrap_or(u32::MAX);
                        // Explicit accelerator choices (W-X2) override the
                        // preset's defaults: GPU offload always, threads when
                        // set, mlock as an OR.
                        placement.gpu_layers = accelerators.gpu_layers;
                        if accelerators.threads > 0 {
                            placement.threads = accelerators.threads;
                        }
                        placement.keep_in_ram = placement.keep_in_ram || accelerators.mlock;
                        // W-X4: KV-cache quantization and flash attention.
                        placement.cache_type_k = accelerators.kv_cache;
                        placement.cache_type_v = accelerators.kv_cache;
                        placement.flash_attention = accelerators.flash_attn;
                        // W-X4 tiering: Full RAM defeats the memory-map so the
                        // whole model stays resident (no SSD paging).
                        placement.allow_ssd_spill = accelerators.ssd_spill;
                        placement.moe_cache_mib = accelerators.moe_cache_mib;
                        placement.experts_in_ram = accelerators.experts_in_ram;
                        let mut engine =
                            tessari_chat_infrastructure::engines::LlamaCppEngine::new(
                                EngineId::new("embedded"),
                                binary,
                                &path,
                                port,
                            )
                            .map_err(|error| error.to_string())?
                            .with_placement(placement);
                        if let Some(drafter) = accelerators.drafter.clone() {
                            engine = engine.with_drafter(drafter);
                        }
                        Ok(engine)
                    };
                    let mut last_error = "no llama-server candidate available".to_string();
                    let mut engine = None;
                    for binary in &candidates {
                        record_event(
                            &event_log,
                            &log_file,
                            "load",
                            &format!("GGUF attempt via {}", binary.display()),
                        );
                        // A construction error (validation) is identical for
                        // every build — abort instead of retrying.
                        let candidate = match build_engine(binary) {
                            Ok(candidate) => candidate,
                            Err(error) => {
                                last_error = error;
                                break;
                            }
                        };
                        match candidate.start().await {
                            Ok(()) => {
                                engine = Some(candidate);
                                break;
                            }
                            Err(error) => {
                                last_error = error.to_string();
                                record_event(
                                    &event_log,
                                    &log_file,
                                    "error",
                                    &format!(
                                        "GGUF via {} failed: {last_error}",
                                        binary.display()
                                    ),
                                );
                            }
                        }
                    }
                    // Every installed build rejected the model file itself —
                    // the signature of tensor types only Prism loads (Bonsai).
                    // Prism is small: install it and try once, so an unknown
                    // quant "just works" without a trip to the Engines page.
                    if engine.is_none() && !turbo_kv && last_error.contains("failed to load model") {
                        let prism_tried = candidates
                            .iter()
                            .any(|binary| binary.to_string_lossy().contains("prism"));
                        if !prism_tried {
                            record_event(
                                &event_log,
                                &log_file,
                                "load",
                                "auto-installing prism: the model was rejected by every installed build",
                            );
                            let attempt = async {
                                let release = tessari_chat_infrastructure::engines::manifest::prism_release()
                                    .await
                                    .map_err(|error| error.to_string())?;
                                let installed = tessari_chat_infrastructure::engines::manifest::install_manifest_engine(
                                    "prism", &release, &engines_root,
                                )
                                .await
                                .map_err(|error| error.to_string())?;
                                engines_service
                                    .register(
                                        "prism".to_string(),
                                        tessari_chat_storage::engines::EngineKind::Language,
                                        installed.tag.clone(),
                                        installed.install_path.to_string_lossy().into_owned(),
                                        release.asset_url.clone(),
                                    )
                                    .await
                                    .map_err(|error| error.to_string())?;
                                Ok::<PathBuf, String>(
                                    installed.install_path.join("bin").join(
                                        tessari_chat_infrastructure::engines::server_binary_name(),
                                    ),
                                )
                            };
                            match attempt.await {
                                Ok(binary) => {
                                    if let Ok(candidate) = build_engine(&binary) {
                                        if let Err(error) = candidate.start().await {
                                            last_error = error.to_string();
                                        } else {
                                            engine = Some(candidate);
                                        }
                                    }
                                }
                                Err(error) => {
                                    last_error =
                                        format!("{last_error} (prism auto-install failed: {error})");
                                }
                            }
                        }
                    }
                    let Some(engine) = engine else {
                        let hint = if turbo_kv {
                            turbo_kv_failure_hint(true)
                        } else if last_error.contains("failed to load model") {
                            " — this build cannot read the model's tensor types; install Prism (Engines page) for Bonsai models"
                        } else {
                            ""
                        };
                        return Err(format!("{last_error}{hint}"));
                    };
                    let mut slot = active.write().await;
                    slot.engine = Some(Arc::new(engine));
                    slot.id = EngineId::new("embedded");
                    slot.label = label.clone();
                    Ok(label)
                }
                LoadRoute::Mlx => {
                    if !cfg!(target_os = "macos") {
                        return Err("the MLX engine runs on macOS (Apple Silicon) only".to_string());
                    }
                    let python = tessari_chat_infrastructure::engines::resolve_python()
                        .ok_or_else(|| {
                            "python3 not found on PATH (set TESSARI_CHAT_PYTHON)".to_string()
                        })?;
                    // mlx_lm wants the model directory; a picked weights file
                    // resolves to its parent.
                    let model_arg = {
                        let picked = PathBuf::from(&path);
                        if picked.is_dir() {
                            path.clone()
                        } else {
                            picked
                                .parent()
                                .map(|parent| parent.to_string_lossy().into_owned())
                                .unwrap_or(path)
                        }
                    };
                    let mut engine = tessari_chat_infrastructure::engines::MlxEngine::new(
                        EngineId::new("mlx"),
                        python,
                        model_arg,
                        port,
                    )
                    .map_err(|error| error.to_string())?;
                    // Speculative decoding rides the same launch (mlx-lm ≥
                    // 0.21, same-tokenizer draft pairs).
                    if let Some(drafter) = accelerators.drafter {
                        engine = engine.with_draft(drafter);
                    }
                    engine.start().await.map_err(|error| error.to_string())?;
                    let mut slot = active.write().await;
                    slot.engine = Some(Arc::new(engine));
                    slot.id = EngineId::new("mlx");
                    slot.label = label.clone();
                    Ok(label)
                }
                LoadRoute::Strata => {
                    let binary = tessari_chat_infrastructure::engines::resolve_strata()
                        .ok_or_else(|| {
                            "strata CLI not found (set TESSARI_CHAT_STRATA)".to_string()
                        })?;
                    // Installed Strata model (`strata://<name>`). The
                    // preferred path is the install run-config served by
                    // serve/server.py — exactly what the Strata app launches;
                    // it never consults the feed, so a feed rename cannot
                    // redirect the launch at a different model or start a
                    // multi-GB download. Only when no install config exists
                    // (files moved, non-standard layout) fall back to the
                    // feed token with the CLI's "Did you mean" repair.
                    let installed_name = path.strip_prefix("strata://").map(str::to_string);
                    let install_config = installed_name
                        .as_deref()
                        .and_then(tessari_chat_infrastructure::engines::strata_models::install_config);
                    let mut size_for_launch = install_config
                        .is_none()
                        .then(|| installed_name.clone())
                        .flatten();
                    if size_for_launch.is_some() {
                        use tessari_chat_infrastructure::engines::strata_models::did_you_mean;
                        let probe = tokio::process::Command::new(&binary)
                            .args([
                                "launch",
                                "--model",
                                size_for_launch.as_deref().unwrap_or_default(),
                                "--plan",
                            ])
                            .output()
                            .await;
                        if let Ok(output) = probe {
                            let stderr = String::from_utf8_lossy(&output.stderr);
                            if !output.status.success() {
                                if let Some(suggestion) = did_you_mean(&stderr) {
                                    size_for_launch = Some(suggestion);
                                }
                            }
                        }
                        record_event(
                            &event_log,
                            &log_file,
                            "load",
                            &format!("strata model {} -> size {}", path, size_for_launch.as_deref().unwrap_or("?")),
                        );
                    }
                    // W-X4 accelerators ride the same launch: the KV chip maps
                    // to `--kv` (Strata format names), a drafter selects MTP
                    // with the chosen tokens-per-verify-window.
                    if accelerators.draft_tokens > 7 {
                        record_event(
                            &event_log,
                            &log_file,
                            "load",
                            "strata MTP draft window chip 8 capped to native MTP maximum 7 tokens",
                        );
                    }
                    let options = tessari_chat_infrastructure::engines::StrataOptions {
                        kv: Some(accelerators.kv_cache.as_strata_kv().to_string()),
                        drafting: if accelerators.dflash2 {
                            tessari_chat_infrastructure::engines::StrataDrafting::Dflash2
                        } else {
                            tessari_chat_infrastructure::engines::StrataDrafting::Mtp
                        },
                        draft_tokens: Some(accelerators.draft_tokens.clamp(1, 7)),
                        ..tessari_chat_infrastructure::engines::StrataOptions::default()
                    };
                    let engine = tessari_chat_infrastructure::engines::StrataEngine::new(
                        EngineId::new("strata"),
                        binary,
                        path.clone(),
                        port,
                        context_tokens,
                        options,
                    )
                    .map_err(|error| error.to_string())?;
                    let engine = match (install_config, size_for_launch) {
                        (Some(config), _) => engine.with_install_config(config),
                        (None, Some(size)) => engine.with_model_size(size),
                        (None, None) => engine,
                    }
                    .with_runtime_dir(engines_root.join(".strata-runtime"));
                    engine.start().await.map_err(|error| error.to_string())?;
                    if engine.is_attached() {
                        record_event(
                            &event_log,
                            &log_file,
                            "load",
                            &format!("attached to already running strata server on port {port}; no new launch overrides applied"),
                        );
                    }
                    let mut slot = active.write().await;
                    slot.engine = Some(Arc::new(engine));
                    slot.id = EngineId::new("strata");
                    slot.label = label.clone();
                    Ok(label)
                }
            }
        })
        .await
    }

    async fn unload_model(&self) -> std::result::Result<(), String> {
        // Terminating the sidecar and clearing the slot is engine work:
        // bridged onto the shared runtime like every other engine call.
        let active = self.active.clone();
        bridge(async move {
            // Take the engine out and drop the write guard before awaiting
            // the shutdown (no lock held across the suspension point).
            let engine = {
                let mut slot = active.write().await;
                slot.label = "No model loaded".to_string();
                slot.engine.take()
            };
            if let Some(engine) = engine {
                engine.shutdown().await;
            }
            Ok(())
        })
        .await
    }

    async fn delete_chat(&self, chat_id: ChatId) -> std::result::Result<(), String> {
        self.services
            .chats
            .delete_chat(chat_id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn compact_chat(&self, chat_id: ChatId) -> std::result::Result<bool, String> {
        StorageStore::compact_chat(self, chat_id).await
    }

    async fn ollama_status(&self) -> std::result::Result<(bool, bool, Vec<String>), String> {
        bridge(async move { Ok(ollama_status_inner().await) }).await
    }

    /// Strata presence: (CLI installed, binary path, version line, installed
    /// model count). Probed when the Engines page opens.
    async fn strata_status(&self) -> std::result::Result<(bool, String, String, usize), String> {
        bridge(async move {
            let Some(binary) = tessari_chat_infrastructure::engines::resolve_strata() else {
                return Ok((false, String::new(), String::new(), 0));
            };
            let path = binary.display().to_string();
            let version = tokio::process::Command::new(&binary)
                .arg("--version")
                .output()
                .await
                .ok()
                .filter(|output| output.status.success())
                .map(|output| {
                    let line = String::from_utf8_lossy(&output.stdout);
                    // "strata 0.2.40 (build 0.1.92; python 3.12.15 at
                    // /Applications/...)" — keep the leading "strata X.Y.Z"
                    // and drop the long parenthetical.
                    let short = line.split(" (build").next().unwrap_or_default();
                    short.trim().chars().take(60).collect()
                })
                .unwrap_or_default();
            let models = tokio::process::Command::new(&binary)
                .args(["models", "list"])
                .output()
                .await
                .ok()
                .filter(|output| output.status.success())
                .map(|output| {
                    tessari_chat_infrastructure::engines::strata_models::parse_models_list(
                        &String::from_utf8_lossy(&output.stdout),
                    )
                    .len()
                })
                .unwrap_or(0);
            Ok((true, path, version, models))
        })
        .await
    }

    async fn start_ollama(&self) -> std::result::Result<(bool, Vec<String>), String> {
        let event_log = self.event_log.clone();
        let log_file = self.log_file.clone();
        bridge(async move {
            let result = start_ollama_inner().await;
            if let Err(error) = &result {
                record_event(&event_log, &log_file, "error", &format!("ollama: {error}"));
            }
            result
        })
        .await
    }

    async fn connect_ollama(&self) -> std::result::Result<String, String> {
        let engines = self.services.engines.clone();
        let active = self.active.clone();
        let event_log = self.event_log.clone();
        let log_file = self.log_file.clone();
        bridge(async move { connect_ollama_inner(engines, active, &event_log, &log_file).await })
            .await
    }

    async fn event_log(&self) -> std::result::Result<Vec<String>, String> {
        Ok(StorageStore::recent_events(self))
    }

    fn stream_reply(
        &self,
        chat_id: ChatId,
        content: String,
        attachments: Vec<String>,
        mode: tessari_chat_ui::ComposerMode,
        effort: tessari_chat_ui::ComposerEffort,
        skill: Option<(String, String)>,
    ) -> futures::stream::BoxStream<'static, std::result::Result<StreamEvent, String>> {
        let chats = self.services.chats.clone();
        let skills_service = self.services.skills.clone();
        let settings_service = self.services.settings.clone();
        let fallback = (self.engine.clone(), self.engine_id.clone());
        let active_slot = self.active.clone();
        let cancel = self.reply_cancel.clone();
        let tool_approval_slot = self.tool_approval.clone();
        let user_question_slot = self.user_question.clone();
        let always_allowed = self.always_allow.clone();
        let compactions = self.compactions.clone();
        let event_log = self.event_log.clone();
        let log_file = self.log_file.clone();
        let mcp_manager = self.mcp_manager.clone();
        let mcp_settings_svc = self.services.settings.clone();
        let ssh_hosts_for_tools = self.ssh_hosts.clone();
        let ssh_transport_for_tools = self.ssh_transport.clone();
        // Default sandbox for chats that never got a working directory: the
        // process cwd of a GUI app is "/" (LaunchServices), and a model let
        // loose on the filesystem root just loops directory probes until the
        // round cap kills the reply (seen in the event log).
        let default_work_dir = self
            .engines_root
            .parent()
            .map(|parent| parent.join("work"))
            .unwrap_or_else(|| PathBuf::from("/tmp/tessari-chat-work"));
        // Our skill folders (`system-skills`, `skills`) are searchable by the skill tool itself.
        let skill_search_dirs: Vec<PathBuf> =
            self.skill_dirs.iter().map(|(_, dir)| dir.clone()).collect();
        let fallback_model_label = self.engine_id.as_str().to_string();
        let hook_handle = self.hook_handle.clone();
        let hook_plugins_svc = self.plugins_service.clone();
        let hook_plugins_root = self.plugins_root.clone();
        // Events are forwarded as they arrive (live tokens), not collected:
        // the worker sends into the channel right after each engine event.
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        let _worker = tokio_runtime().spawn(async move {
            cancel.store(false, std::sync::atomic::Ordering::SeqCst);
            let send = |event: std::result::Result<StreamEvent, String>| {
                // Every engine error lands in the event log before it reaches
                // the UI — a chat that "just breaks off" leaves a trail.
                if let Err(error) = &event {
                    record_event(&event_log, &log_file, "error", &format!("stream: {error}"));
                }
                let _ = sender.unbounded_send(event);
            };
            let (engine, engine_id, active_label) = {
                let active = active_slot.read().await;
                match &active.engine {
                    Some(engine) => (engine.clone(), active.id.clone(), active.label.clone()),
                    None => (fallback.0.clone(), fallback.1.clone(), String::new()),
                }
            };
            let turn_prompt_for_tools = content.clone();
            if let Err(error) = chats
                .append_message(chat_id, Role::User, content, attachments)
                .await
                .map_err(|error| error.to_string())
            {
                send(Err(error));
                return;
            }
            let mut chat = match chats.get_chat(chat_id).await {
                Ok(chat) => chat,
                Err(error) => {
                    send(Err(error.to_string()));
                    return;
                }
            };
            let model = request_model_name(&active_label, &fallback_model_label);
            // Agent loop: the model may call tools; each call is executed
            // inside the chat's working directory and fed back as a system
            // message, until a round produces no tool calls (bounded).
            let turn_strategy = chat.execution_strategy();
            let turn_remote_target = chat.remote_target().cloned();
            let turn_plan = match crate::worktree_turn::plan_turn_working_dir(
                chat.working_dir(),
                turn_strategy,
                chat.worktree_dir(),
                &default_work_dir,
                chat.worktree_dir().is_some_and(|d| std::path::Path::new(d).is_dir()),
            ) {
                Ok(plan) => plan,
                Err(notice) => {
                    send(Err(notice));
                    return;
                }
            };
            if turn_plan.persist_project_default {
                std::fs::create_dir_all(&turn_plan.effective_dir).ok();
            }
            let mut working_dir = Some(turn_plan.effective_dir);
            if turn_plan.persist_project_default {
                if let Some(dir) = &working_dir {
                    if let Ok(updated) = chats
                        .set_chat_working_dir(chat_id, dir.clone())
                        .await
                    {
                        chat = updated;
                    }
                }
            }
            send(Ok(StreamEvent::Chat(chat.clone())));
            if let Some(svc) = &hook_plugins_svc {
                let _ = hook_handle.refresh(svc, &hook_plugins_root).await;
            }
            if !hook_handle.is_empty() {
                hook_handle.seed_injected_skills_from_messages(chat_id, &chat);
                if let Some((skill_name, _)) = &skill {
                    hook_handle.record_injected_skill(chat_id, skill_name);
                }
            }
            let hook_cwd = working_dir.as_deref().map(PathBuf::from).unwrap_or_else(|| default_work_dir.clone());
            let hook_mode = match mode {
                tessari_chat_ui::ComposerMode::ChatOnly => "chat_only",
                tessari_chat_ui::ComposerMode::AskFirst => "ask_first",
                tessari_chat_ui::ComposerMode::ReadOnly => "read_only",
                tessari_chat_ui::ComposerMode::Auto => "auto",
            };
            let context_window_tokens = engine.context_window().unwrap_or(0);
            // Skill catalog + tool entries come ONLY from our skill folders and
            // registered custom folders (never Strata's folders). The skill
            // tool also searches these folders live by name on cache miss.
            let search_dirs = skill_search_dirs.clone();
            let records = skills_service.list().await.unwrap_or_default();
            let (entries, custom_skill_folders) =
                build_turn_skill_entries(&records, &search_dirs);
            let mut skill_roots = search_dirs.clone();
            for entry in &entries {
                if !skill_roots.contains(&entry.folder) {
                    skill_roots.push(entry.folder.clone());
                }
            }
            let skill_entries = enabled_skill_entries_only(&records, entries);
            let disabled_skill_folders: Vec<std::path::PathBuf> = records
                .iter()
                .filter(|r| !r.enabled)
                .map(|r| std::path::PathBuf::from(&r.path))
                .collect();
            let disabled_skill_names: Vec<String> = records
                .iter()
                .filter(|r| !r.enabled)
                .map(|r| r.name.clone())
                .collect();
            let skills_note = if skill_entries.is_empty() {
                None
            } else {
                Some(skills_context_note_for_entries(&skill_entries))
            };
            // The default system prompt (Settings screen) leads the history
            // when the chat itself does not start with a system message.
            let app_settings: tessari_chat_ui::AppSettings = settings_service
                .get("app_settings")
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
            use crate::loop_guard::{LoopGuard, LoopStop, RecoveryDecision};
            use std::sync::atomic::Ordering;

            let mut offered_tools = crate::loop_guard::focus_tools_for_turn(mode, &turn_prompt_for_tools);
            if mode == tessari_chat_ui::ComposerMode::Auto {
                offered_tools.push(crate::loop_guard::tool_search_spec());
            }
            let declared_names: Vec<String> =
                tessari_chat_infrastructure::tools::tool_specs()
                    .iter()
                    .map(|spec| spec.name.clone())
                    .collect();
            let mcp_sources = mcp_manager.connected_tools_snapshot().await;
            let mcp_tool_prefs = crate::mcp_tool_prefs::load_tool_prefs(&mcp_settings_svc).await;
            let mcp_offer = crate::mcp_tools::build_mcp_tool_offer(
                &mcp_sources,
                &declared_names,
                mode,
                &turn_prompt_for_tools,
                &mcp_tool_prefs,
            );
            offered_tools.extend(mcp_offer.specs.iter().cloned());
            let mut guard = LoopGuard::new();
            let mut pending_notices: Vec<String> = Vec::new();
            let mut rounds_done: u32 = 0;
            let mut last_prompt_tokens: u64 = 0;
            let goal_store = tessari_chat_infrastructure::tools::shared_goal_store();
            let mut goal_authority =
                tessari_chat_infrastructure::tools::GoalAuthority::DirectHuman;
            let supports_images = engine.supports_images();
            let mut turn_hook_notes: Vec<String> = Vec::new();
            let mut stop_continued = false;
            if !hook_handle.is_empty() {
                if hook_handle.try_mark_session_started(chat_id) {
                    let mut ss_in = crate::hook_runtime::HookEventInput::base(
                        tessari_chat_infrastructure::plugins::hooks::HookEvent::SessionStart,
                        hook_cwd.clone(),
                        hook_mode,
                    );
                    ss_in.session_source =
                        if chat.messages().len() > 1 { "resume" } else { "startup" }.to_string();
                    ss_in.prompt = turn_prompt_for_tools.clone();
                    let ss_out = hook_handle.fire(chat_id, ss_in).await;
                    crate::hook_delivery::deliver_hook_outcome(
                        &ss_out,
                        &mut turn_hook_notes,
                        &hook_handle,
                        &chats,
                        chat_id,
                        Some(&sender),
                    )
                    .await;
                }
                let mut up_in = crate::hook_runtime::HookEventInput::base(
                    tessari_chat_infrastructure::plugins::hooks::HookEvent::UserPromptSubmit,
                    hook_cwd.clone(),
                    hook_mode,
                );
                up_in.prompt = turn_prompt_for_tools.clone();
                up_in.session_source = "user_prompt".to_string();
                let up_out = hook_handle.fire(chat_id, up_in).await;
                if let Some(reason) = &up_out.deny_reason {
                    for notice in &up_out.notices {
                        let _ = sender.unbounded_send(Ok(StreamEvent::PluginHookNotice(notice.clone())));
                    }
                    let _ = hook_handle
                        .persist_emissions(&chats, chat_id, &up_out.emissions)
                        .await;
                    if let Err(error) = append_chat_row(
                        &chats,
                        chat_id,
                        Role::System,
                        format!("[plugin hook blocked prompt] {reason}"),
                        0,
                        0,
                    )
                    .await
                    {
                        send(Err(error));
                        return;
                    }
                    if let Ok(fresh) = chats.get_chat(chat_id).await {
                        send(Ok(StreamEvent::Chat(fresh)));
                    }
                    return;
                }
                crate::hook_delivery::deliver_hook_outcome(
                    &up_out,
                    &mut turn_hook_notes,
                    &hook_handle,
                    &chats,
                    chat_id,
                    Some(&sender),
                )
                .await;
            }

            loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let mut history = match chats.get_chat(chat_id).await {
                    Ok(chat) => chat
                        .messages()
                        .iter()
                        .filter(|m| !m.content().starts_with("[tool plugin_hook "))
                        .cloned()
                        .collect::<Vec<_>>(),
                    Err(error) => {
                        send(Err(error.to_string()));
                        return;
                    }
                };
                // Compaction hides everything older than the kept tail and
                // leads with the summary note (stored rows stay untouched).
                let compaction = compactions
                    .lock()
                    .ok()
                    .and_then(|map| map.get(&chat_id).cloned());
                if let Some(compaction) = compaction {
                    let keep_from = compaction.keep_from;
                    history.retain(|message| message.created_at() >= keep_from);
                    if let Ok(note) = tessari_chat_core::chats::ChatMessage::new(
                        tessari_chat_types::MessageId::new(),
                        chat_id,
                        Role::System,
                        format!("Summary of the earlier conversation: {}", compaction.summary),
                        std::time::SystemTime::now(),
                    ) {
                        history.insert(0, note);
                    }
                }

                // Standing instructions lead the history as one merged system
                // block (user prompt, agent prompt matching mode, skills, skill
                // command); wire_history merges contiguous leading System rows.
                let mut standing_texts: Vec<String> = Vec::new();
                // Built-in system prompt ALWAYS first; Settings prompt is additional
                // (never replaces built-in, never skipped because a System row exists).
                if let Some(builtin_prompt) =
                    crate::loop_guard::agent_system_prompt_for(mode, working_dir.as_deref())
                {
                    standing_texts.push(builtin_prompt);
                }
                if !app_settings.system_prompt.trim().is_empty() {
                    standing_texts.push(format!(
                        "Additional user instructions:\n{}",
                        app_settings.system_prompt.trim()
                    ));
                }
                if let Some(note) = &skills_note {
                    standing_texts.push(note.clone());
                }
                for note in &turn_hook_notes {
                    standing_texts.push(note.clone());
                }
                if let Some((skill_name, skill_text)) = &skill {
                    standing_texts.push(format!("[skill {skill_name}]\n{skill_text}"));
                }
                let mut leading_messages: Vec<tessari_chat_core::chats::ChatMessage> =
                    Vec::with_capacity(standing_texts.len());
                for text in standing_texts {
                    if let Ok(message) = tessari_chat_core::chats::ChatMessage::new(
                        tessari_chat_types::MessageId::new(),
                        chat_id,
                        Role::System,
                        text,
                        std::time::SystemTime::now(),
                    ) {
                        leading_messages.push(message);
                    }
                }
                leading_messages.append(&mut history);
                let mut history = leading_messages;

                // Per-turn reminders/nudges ride as trailing ephemeral System
                // rows; wire_history turns non-leading System rows into
                // role:"user" in place right after tool results (Strata rule).
                for notice in pending_notices.drain(..) {
                    if let Ok(message) = tessari_chat_core::chats::ChatMessage::new(
                        tessari_chat_types::MessageId::new(),
                        chat_id,
                        Role::System,
                        notice,
                        std::time::SystemTime::now(),
                    ) {
                        history.push(message);
                    }
                }

                let history_snapshot = history;
                let build_request =
                    |effort_level: Option<tessari_chat_core::engines::ReasoningEffort>| {
                        ChatRequest::new(
                            chat_id,
                            engine_id.clone(),
                            history_snapshot.clone(),
                            model.clone(),
                        )
                        .map(|request| request.with_tools(offered_tools.clone()))
                        .map(|request| request.with_effort(effort_level))
                        .map(|request| {
                            request.with_thinking_off(
                                effort == tessari_chat_ui::ComposerEffort::Off,
                            )
                        })
                        .map_err(|error| error.to_string())
                    };
                let map_effort = |effort_value: tessari_chat_ui::ComposerEffort| {
                    match effort_value {
                        tessari_chat_ui::ComposerEffort::Off => None,
                        tessari_chat_ui::ComposerEffort::Low => {
                            Some(tessari_chat_core::engines::ReasoningEffort::Low)
                        }
                        tessari_chat_ui::ComposerEffort::Medium => {
                            Some(tessari_chat_core::engines::ReasoningEffort::Medium)
                        }
                        tessari_chat_ui::ComposerEffort::High => {
                            Some(tessari_chat_core::engines::ReasoningEffort::High)
                        }
                        tessari_chat_ui::ComposerEffort::XHigh => {
                            Some(tessari_chat_core::engines::ReasoningEffort::XHigh)
                        }
                    }
                };
                let mut request = match build_request(map_effort(effort)) {
                    Ok(request) => request,
                    Err(error) => {
                        send(Err(error));
                        return;
                    }
                };
                let mut attempt_with_effort = true;
                let mut transport_retries: u32 = 0;
                let outcome = loop {
                    let round_acc = std::sync::Arc::new(std::sync::Mutex::new(RoundAccum::default()));
                    let acc_for_send = std::sync::Arc::clone(&round_acc);
                    let round_send = |ev: std::result::Result<StreamEvent, String>| {
                        if let Ok(StreamEvent::Token(delta)) = &ev {
                            if let Ok(mut a) = acc_for_send.lock() {
                                a.text.push_str(delta);
                                a.saw_output = true;
                            }
                        } else if let Ok(StreamEvent::Reasoning(delta)) = &ev {
                            if let Ok(mut a) = acc_for_send.lock() {
                                a.reasoning.push_str(delta);
                                a.saw_output = true;
                            }
                        } else if let Ok(StreamEvent::ToolCall { .. }) = &ev {
                            if let Ok(mut a) = acc_for_send.lock() {
                                a.saw_output = true;
                            }
                        }
                        send(ev);
                    };
                    match stream_round(&engine, request.clone(), &round_send, &cancel).await {
                        Ok(outcome) => break outcome,
                        Err(error) => {
                            if attempt_with_effort {
                                if let Some(levels) = parse_supported_efforts(&error) {
                                    attempt_with_effort = false;
                                    send(Ok(StreamEvent::SupportedEfforts(levels)));
                                    request = match build_request(None) {
                                        Ok(request) => request,
                                        Err(error) => {
                                            send(Err(error));
                                            return;
                                        }
                                    };
                                    continue;
                                }
                            }
                            let (partial_text, partial_reasoning, saw_output) = round_acc
                                .lock()
                                .map(|a| (a.text.clone(), a.reasoning.clone(), a.saw_output))
                                .unwrap_or_default();
                            // Transient transport errors BEFORE any output of this round are safe
                            // to retry: no token/call was streamed to UI and no tool ran yet.
                            if !saw_output
                                && transport_retries < 2
                                && is_transient_transport_error(&error)
                            {
                                transport_retries = transport_retries.saturating_add(1);
                                record_event(
                                    &event_log,
                                    &log_file,
                                    "stream",
                                    &format!("retrying transport error before output (attempt {transport_retries}): {error}"),
                                );
                                tokio::time::sleep(std::time::Duration::from_millis(
                                    u64::from(transport_retries).saturating_mul(250),
                                ))
                                .await;
                                continue;
                            }
                            // Persist partial output of the failed round so a network drop never
                            // throws away the model's work (history must survive the error).
                            let clean_partial = crate::loop_guard::clean_assistant_text(&partial_text);
                            if !clean_partial.trim().is_empty() {
                                if let Err(save_err) = append_chat_row_with_reasoning(
                                    &chats,
                                    chat_id,
                                    Role::Assistant,
                                    clean_partial,
                                    0,
                                    0,
                                    &partial_reasoning,
                                )
                                .await
                                {
                                    record_event(
                                        &event_log,
                                        &log_file,
                                        "error",
                                        &format!("failed to persist partial reply on error: {save_err}"),
                                    );
                                }
                            }
                            // Send the store-truth chat before the error so UI replaces its stale
                            // turn-start snapshot with every persisted round and partial row.
                            if let Ok(fresh) = chats.get_chat(chat_id).await {
                                send(Ok(StreamEvent::Chat(fresh)));
                            }
                            send(Err(error));
                            return;
                        }
                    }
                };
                last_prompt_tokens = outcome.prompt_tokens;

                // Repeat reminders (Strata DSH thresholds 3, 5, 8) queue for
                // the next prompt so they arrive AFTER this round's results.
                for call in &outcome.calls {
                    if let Some(reminder) = guard.observe_call(&call.name, &call.arguments) {
                        pending_notices.push(reminder);
                    }
                }

                if outcome.calls.is_empty() && !outcome.unread {
                    if !outcome.text.trim().is_empty() {
                        if let Err(error) = append_chat_row_with_reasoning(
                            &chats,
                            chat_id,
                            Role::Assistant,
                            outcome.text.clone(),
                            outcome.prompt_tokens,
                            outcome.completion_tokens,
                            &outcome.reasoning,
                        )
                        .await
                        {
                            send(Err(error));
                            return;
                        }
                    }
                    if outcome.finish_reason.as_deref() == Some("length")
                        && !cancel.load(Ordering::Relaxed)
                    {
                        match guard.request_recovery(false) {
                            RecoveryDecision::Nudge(nudge) => {
                                pending_notices.push(nudge);
                                continue;
                            }
                            RecoveryDecision::Stop(reason) => {
                                let _ = append_chat_row(
                                    &chats, chat_id, Role::Assistant, reason.note(), 0, 0,
                                )
                                .await;
                                break;
                            }
                        }
                    }
                    // Automatic goal continuation (dsh goal-round driver): only in modes
                    // that offer update_goal, never after Stop, bounded by the loop ceiling.
                    if matches!(
                        mode,
                        tessari_chat_ui::ComposerMode::Auto | tessari_chat_ui::ComposerMode::AskFirst
                    ) && !cancel.load(Ordering::Relaxed)
                    {
                        if let Some(next_goal) = tessari_chat_infrastructure::tools::start_next_goal_round(
                            chat_id.to_string().as_str(),
                            goal_store,
                        ) {
                            if rounds_done >= crate::loop_guard::ABSOLUTE_MAX_ROUNDS {
                                let note = LoopStop::RoundCeiling.note();
                                record_event(&event_log, &log_file, "stream", note.as_str());
                                let _ = append_chat_row(
                                    &chats, chat_id, Role::Assistant, note, 0, 0,
                                )
                                .await;
                                break;
                            }
                            rounds_done = rounds_done.saturating_add(1);
                            if let Some(reason) = guard.end_step() {
                                record_event(&event_log, &log_file, "stream", reason.note().as_str());
                                let _ = append_chat_row(
                                    &chats, chat_id, Role::Assistant, reason.note(), 0, 0,
                                )
                                .await;
                                break;
                            }
                            goal_authority =
                                tessari_chat_infrastructure::tools::GoalAuthority::GoalRound {
                                    goal_id: next_goal.goal_id,
                                    revision: next_goal.revision,
                                    round: next_goal.round,
                                };
                            pending_notices.push(next_goal.prompt);
                            continue;
                        }
                    }
                    if mode != tessari_chat_ui::ComposerMode::ChatOnly
                        && !cancel.load(Ordering::Relaxed)
                    {
                        let sub_notices = crate::delegation_loop::collect_subagent_turn_end(
                            &crate::subagents::shared_subagents(),
                            chat_id.to_string().as_str(),
                            cancel.as_ref(),
                            std::time::Duration::from_secs(90),
                        )
                        .await;
                        if !sub_notices.is_empty() {
                            if rounds_done >= crate::loop_guard::ABSOLUTE_MAX_ROUNDS {
                                let note = LoopStop::RoundCeiling.note();
                                let _ = append_chat_row(
                                    &chats, chat_id, Role::Assistant, note, 0, 0,
                                )
                                .await;
                                break;
                            }
                            rounds_done = rounds_done.saturating_add(1);
                            if let Some(reason) = guard.end_step() {
                                record_event(&event_log, &log_file, "stream", reason.note().as_str());
                                let _ = append_chat_row(
                                    &chats, chat_id, Role::Assistant, reason.note(), 0, 0,
                                )
                                .await;
                                break;
                            }
                            for n in sub_notices {
                                pending_notices.push(n);
                            }
                            continue;
                        }
                    }
                    if cancel.load(Ordering::Relaxed) {
                        crate::subagents::shared_subagents()
                            .cancel_all_for_owner(&chat_id.to_string());
                    }
                    if !hook_handle.is_empty()
                        && !cancel.load(Ordering::Relaxed)
                        && !stop_continued
                    {
                        let mut st_in = crate::hook_runtime::HookEventInput::base(
                            tessari_chat_infrastructure::plugins::hooks::HookEvent::Stop,
                            hook_cwd.clone(),
                            hook_mode,
                        );
                        st_in.last_assistant_message = outcome.text.clone();
                        st_in.context_text = turn_prompt_for_tools.clone();
                        st_in.context_tokens = Some(last_prompt_tokens);
                        st_in.context_window_tokens = context_window_tokens;
                        let st_out = hook_handle.fire(chat_id, st_in).await;
                        let mut stop_notes: Vec<String> = Vec::new();
                        crate::hook_delivery::deliver_hook_outcome(
                            &st_out,
                            &mut stop_notes,
                            &hook_handle,
                            &chats,
                            chat_id,
                            Some(&sender),
                        )
                        .await;
                        if let Some(d) = st_out.deny_reason {
                            if rounds_done < crate::loop_guard::ABSOLUTE_MAX_ROUNDS {
                                stop_continued = true;
                                for n in stop_notes {
                                    pending_notices.push(n);
                                }
                                pending_notices.push(d);
                                rounds_done = rounds_done.saturating_add(1);
                                continue;
                            }
                        }
                    }
                    break;
                }

                // Tool round: persist the machine ⚒ turn FIRST (preamble and
                // engine call ids preserved inside), then each tool result
                // immediately after — never a separate assistant text row
                // between tool calls and results.
                if !outcome.calls.is_empty() {
                    let triples: Vec<(String, String, String)> = outcome
                        .calls
                        .iter()
                        .map(|c| (c.id.clone(), c.name.clone(), c.arguments.clone()))
                        .collect();
                    let calls_line =
                        tessari_chat_infrastructure::engines::encode_tool_turn_record(
                            &outcome.text,
                            &triples,
                        );
                    if let Err(error) = append_chat_row_with_reasoning(
                        &chats,
                        chat_id,
                        Role::Assistant,
                        calls_line,
                        0,
                        0,
                        &outcome.reasoning,
                    )
                    .await
                    {
                        send(Err(error));
                        return;
                    }
                }

                let mut cancelled_mid_tools = false;
                let chat_key_for_memory = chat_id.to_string();
                for (index, call) in outcome.calls.iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        for remaining in &outcome.calls[index..] {
                            let row = tool_result_message(
                                &remaining.name,
                                &remaining.arguments,
                                "error: tool call aborted before dispatch",
                            );
                            if let Err(error) =
                                append_chat_row(&chats, chat_id, Role::System, row, 0, 0).await
                            {
                                send(Err(error));
                                return;
                            }
                        }
                        cancelled_mid_tools = true;
                        break;
                    }
                    let name = call.name.as_str();
                    let arguments = call.arguments.as_str();
                    if mode == tessari_chat_ui::ComposerMode::Auto
                        && name == crate::loop_guard::TOOL_SEARCH_NAME
                    {
                        let parsed: serde_json::Value =
                            serde_json::from_str(arguments).unwrap_or(serde_json::Value::Null);
                        let load_all = parsed
                            .get("load_all")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let query = parsed
                            .get("query")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let mode_pool = crate::loop_guard::offered_tools_for_mode(mode);
                        let added = crate::loop_guard::search_catalog_tools(
                            &mode_pool,
                            &offered_tools,
                            query,
                            load_all,
                        );
                        let added_names: Vec<String> = added.iter().map(|s| s.name.clone()).collect();
                        let n_added = added.len();
                        for spec in added {
                            offered_tools.push(spec);
                        }
                        let visible_native = offered_tools
                            .iter()
                            .filter(|s| s.name != crate::loop_guard::TOOL_SEARCH_NAME)
                            .count();
                        let result_text = if n_added == 0 {
                            format!(
                                "Matching tools are already visible ({visible_native} native tools currently offered). Call one of the offered tools or pass a broader query / load_all: true."
                            )
                        } else {
                            format!(
                                "Loaded {n_added} additional tools; now {visible_native} native tools visible. Newly loaded: {}",
                                added_names.join(", ")
                            )
                        };
                        record_event(
                            &event_log,
                            &log_file,
                            "tool",
                            &format!("tool {name} -> loaded {n_added} tools ({visible_native} visible)"),
                        );
                        send(Ok(StreamEvent::ToolFinished {
                            name: name.to_string(),
                            output: result_text.clone(),
                            failed: false,
                        }));
                        if let Err(error) = append_chat_row(
                            &chats,
                            chat_id,
                            Role::System,
                            tool_result_message(name, arguments, &result_text),
                            0,
                            0,
                        )
                        .await
                        {
                            send(Err(error));
                            return;
                        }
                        continue;
                    }
                    let is_mcp_call = crate::mcp_tools::is_mcp_tool_name(name);
                    let declared = declared_names.iter().any(|n| n == name);
                    let tool_read_only = if is_mcp_call {
                        false
                    } else {
                        tessari_chat_infrastructure::tools::is_read_only(name)
                    };
                    let gate_decision = crate::tool_gate::decide_tool_gate(
                        mode,
                        tool_read_only,
                        always_allowed
                            .lock()
                            .map(|m| m.allows(&chat_key_for_memory, name))
                            .unwrap_or(false),
                        cancel.load(Ordering::Relaxed),
                    );
                    let mut gate_denial: Option<String> = if !declared && !is_mcp_call {
                        Some(format!(
                            "error: {}",
                            crate::loop_guard::no_such_tool_correction(name, &declared_names)
                        ))
                    } else {
                        match gate_decision {
                            crate::tool_gate::ToolGateDecision::Run
                            | crate::tool_gate::ToolGateDecision::NeedApproval => None,
                            crate::tool_gate::ToolGateDecision::DenyChatOnly
                            | crate::tool_gate::ToolGateDecision::DenyReadOnly
                            | crate::tool_gate::ToolGateDecision::DenyCancelled => {
                                Some(gate_decision.refusal_text().to_string())
                            }
                        }
                    };
                    if gate_denial.is_none() && !hook_handle.is_empty() {
                        let mut pre_in = crate::hook_runtime::HookEventInput::base(
                            tessari_chat_infrastructure::plugins::hooks::HookEvent::PreToolUse,
                            working_dir.as_deref().map(PathBuf::from).unwrap_or_else(|| hook_cwd.clone()),
                            hook_mode,
                        );
                        pre_in.tool_name = name.to_string();
                        pre_in.tool_input_json = arguments.to_string();
                        pre_in.prompt = turn_prompt_for_tools.clone();
                        pre_in.context_tokens = Some(last_prompt_tokens);
                        pre_in.context_window_tokens = context_window_tokens;
                        let pre_out = hook_handle.fire(chat_id, pre_in).await;
                        crate::hook_delivery::deliver_hook_outcome(
                            &pre_out,
                            &mut pending_notices,
                            &hook_handle,
                            &chats,
                            chat_id,
                            Some(&sender),
                        )
                        .await;
                        if let Some(hd) = pre_out.deny_reason {
                            gate_denial = Some(format!("error: {hd}"));
                        }
                    }
                    if gate_denial.is_none()
                        && matches!(
                            gate_decision,
                            crate::tool_gate::ToolGateDecision::NeedApproval
                        )
                    {
                        let decided = {
                            let id = format!("ap-{rounds_done}-{index}");
                            let (tx, mut rx) = tokio::sync::oneshot::channel();
                            *tool_approval_slot.lock().await = Some(PendingApproval {
                                id: id.clone(),
                                chat_key: chat_key_for_memory.clone(),
                                name: name.to_string(),
                                sender: tx,
                            });
                            send(Ok(StreamEvent::ToolApproval {
                                id: id.clone(),
                                name: name.to_string(),
                                arguments: arguments.to_string(),
                            }));
                            let mut approved = false;
                            loop {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                match tokio::time::timeout(
                                    std::time::Duration::from_millis(100),
                                    &mut rx,
                                )
                                .await
                                {
                                    Ok(Ok(decision)) => {
                                        approved = decision;
                                        break;
                                    }
                                    Ok(Err(_)) => break,
                                    Err(_) => continue,
                                }
                            }
                            let mut slot = tool_approval_slot.lock().await;
                            if slot.as_ref().map(|p| p.id == id).unwrap_or(false) {
                                *slot = None;
                            }
                            drop(slot);
                            approved
                                };
                                let final_decision = crate::tool_gate::post_wait_decision(
                                    gate_decision,
                                    cancel.load(Ordering::Relaxed),
                                );
                                if final_decision == crate::tool_gate::ToolGateDecision::DenyCancelled {
                                    gate_denial = Some(
                                        "error: tool call aborted before dispatch".to_string(),
                                    );
                                } else if decided && !cancel.load(Ordering::Relaxed) {
                                    gate_denial = None;
                                } else {
                                    let refusal = final_decision.refusal_text();
                                    gate_denial = if refusal.is_empty() {
                                        Some("error: not approved by the user".to_string())
                                    } else {
                                        Some(refusal.to_string())
                                    };
                                }
                    }
                    let output: String = if let Some(denial) = gate_denial {
                        denial
                    } else if let Some(target) = turn_remote_target.as_ref() {
                        crate::remote_turn::execute_remote_ssh_tool(
                            name,
                            arguments,
                            target,
                            ssh_hosts_for_tools.as_ref(),
                            &ssh_transport_for_tools,
                        )
                        .await
                    } else if is_mcp_call {
                        crate::mcp_tools::execute_mcp_call(
                            &mcp_manager,
                            &mcp_offer.routes,
                            name,
                            arguments,
                            cancel.clone(),
                            &mcp_tool_prefs,
                        )
                        .await
                    } else if name == "todo_write" {
                        match tessari_chat_infrastructure::tools::execute_todo_write_or_summary(arguments) {
                            Ok(summary) => {
                                send(Ok(StreamEvent::TodoList(parse_todo_tasks(arguments))));
                                summary
                            }
                            Err(error) => format!("error: {error}"),
                        }
                    } else if tessari_chat_infrastructure::tools::is_delegation_tool(name) {
                        let wd_now = working_dir.clone().unwrap_or_else(|| {
                            default_work_dir.to_string_lossy().into_owned()
                        });
                        let raw_hist = chats
                            .get_chat(chat_id)
                            .await
                            .map(|c| c.messages().to_vec())
                            .unwrap_or_default();
                        let eng_id = engine_id.clone();
                        let (providers, allowed_routes) = crate::delegation_loop::default_route_catalog(
                            &model,
                            &eng_id,
                            &active_label,
                        );
                        let child_ctx = crate::child_agent::ChildContext {
                            engine: engine.clone(),
                            engine_id: eng_id,
                            model: model.clone(),
                            working_dir: wd_now,
                            mode,
                            owner: chat_id.to_string(),
                            cancel: cancel.clone(),
                            parent_history: raw_hist,
                            skill_roots: skill_roots.clone(),
                            providers,
                            allowed_routes,
                        };
                        let parsed_args: serde_json::Value = serde_json::from_str(arguments)
                            .unwrap_or_else(|_| serde_json::json!({}));
                        match crate::delegation_loop::execute_delegation_loop_tool(
                            name,
                            &parsed_args,
                            &child_ctx,
                            &crate::subagents::shared_subagents(),
                        )
                        .await
                        {
                            Ok(out) => out,
                            Err(e) => format!("error: {e}"),
                        }
                    } else if name == "ask_user_question" {
                        match tessari_chat_infrastructure::tools::parse_ask_user_questions(arguments) {
                            Err(error) => format!("error: {error}"),
                            Ok(items) => {
                                let qid = format!("uq-{rounds_done}-{index}");
                                let questions: Vec<tessari_chat_ui::UserQuestionItem> = items
                                    .iter()
                                    .map(|q| tessari_chat_ui::UserQuestionItem {
                                        id: q.id.clone(),
                                        question: q.question.clone(),
                                        header: q.header.clone(),
                                        options: q
                                            .options
                                            .iter()
                                            .map(|o| tessari_chat_ui::UserQuestionOption {
                                                label: o.label.clone(),
                                                description: o.description.clone(),
                                            })
                                            .collect(),
                                        multi_select: q.multi_select,
                                    })
                                    .collect();
                                run_user_question_bridge(
                                    &user_question_slot,
                                    &qid,
                                    questions,
                                    &send,
                                    &cancel,
                                )
                                .await
                            }
                        }
                    } else {
                        let name_for_call = name.to_string();
                        let arguments_for_call = arguments.to_string();
                        let working_dir_for_call = working_dir.clone();
                        let skill_roots = skill_roots.clone();
                        let skill_entries = skill_entries.clone();
                        let search_dirs_for_skill = search_dirs.clone();
                        let custom_folders_for_skill = custom_skill_folders.clone();
                        let disabled_folders_for_tool = disabled_skill_folders.clone();
                        let disabled_names_for_tool = disabled_skill_names.clone();
                        let owner_for_call = chat_id.to_string();
                        let image_route_for_call = Some(
                            tessari_chat_infrastructure::tools::ImageRouteInfo {
                                model_label: model.clone(),
                                supports_images,
                            },
                        );
                        let authority_for_call = goal_authority.clone();
                        let cancel_for_tool = cancel.clone();
                        let join = tokio::task::spawn_blocking(move || {

                            if tessari_chat_infrastructure::tools::is_skill_tool(
                                &name_for_call,
                            ) {
                                return tessari_chat_infrastructure::tools::ToolSessionOutcome {
                                    result: tessari_chat_infrastructure::tools::execute_skill_tool_searching(
                                        &name_for_call,
                                        &arguments_for_call,
                                        &skill_entries,
                                        &search_dirs_for_skill,
                                        &custom_folders_for_skill,
                                        &disabled_folders_for_tool,
                                        &disabled_names_for_tool,
                                    ),
                                    new_working_dir: None,
                                    deferred_notice: None,
                                };
                            }
                            let ctx = tessari_chat_infrastructure::tools::ToolSessionContext {
                                owner: Some(owner_for_call.as_str()),
                                image_route: image_route_for_call,
                                goal_authority: authority_for_call,
                                goal_store,
                                cancel: Some(cancel_for_tool),
                            };
                            tessari_chat_infrastructure::tools::execute_tool_session(
                                &name_for_call,
                                &arguments_for_call,
                                working_dir_for_call.as_deref(),
                                &skill_roots,
                                &ctx,
                            )
                        });
                        let joined_res = tokio::select! {
                            biased;
                            r = join => r.map_err(|e| format!("{e}")),
                            _ = async {
                                while !cancel.load(Ordering::Relaxed) {
                                    let _ = tokio::time::timeout(
                                        std::time::Duration::from_millis(25),
                                        std::future::pending::<()>(),
                                    )
                                    .await;
                                }
                            } => Err("tool call aborted before dispatch".to_string()),
                        };
                        match joined_res {
                            Ok(outcome) => {
                                if let Some(dir) = outcome.new_working_dir {
                                    working_dir = Some(dir.clone());
                                    if crate::worktree_turn::persists_tool_cd_to_project(turn_strategy) {
                                        if let Ok(updated) =
                                            chats.set_chat_working_dir(chat_id, dir).await
                                        {
                                            chat = updated;
                                            send(Ok(StreamEvent::Chat(chat.clone())));
                                        }
                                    }
                                }
                                if let Some(notice) = outcome.deferred_notice {
                                    pending_notices.push(notice);
                                }
                                match outcome.result {
                                    Ok(value) => value,
                                    Err(error) => format!("error: {error}"),
                                }
                            }
                            Err(error) => format!("error: {error}"),
                        }
                    };
                    let failed = crate::loop_guard::is_tool_error_result(name, &output);
                    let pruned = if is_mcp_call {
                        output.clone()
                    } else {
                        tessari_chat_infrastructure::tools::prune_tool_output_for(name, &output)
                    };
                    let detail = if failed {
                        let cut = pruned
                            .char_indices()
                            .nth(160)
                            .map(|(idx, _)| idx)
                            .unwrap_or(pruned.len());
                        format!(": {}", &pruned[..cut])
                    } else {
                        String::new()
                    };
                    record_event(
                        &event_log,
                        &log_file,
                        "tool",
                        &format!(
                            "{name} -> {} chars{}{detail}",
                            pruned.len(),
                            if failed { " (failed)" } else { "" }
                        ),
                    );
                    send(Ok(StreamEvent::ToolFinished {
                        name: name.to_string(),
                        output: pruned.chars().take(4_000).collect(),
                        failed,
                    }));
                    guard.observe_result(name, arguments, failed, &pruned);
                    if let Err(error) = append_chat_row(
                        &chats,
                        chat_id,
                        Role::System,
                        tool_result_message(name, arguments, &pruned),
                        0,
                        0,
                    )
                    .await
                    {
                        send(Err(error));
                        return;
                    }
                    if !hook_handle.is_empty() {
                        hook_handle.record_tool_outcome(
                            chat_id, name, arguments, &output, failed,
                        );
                        let mut post_in = crate::hook_runtime::HookEventInput::base(
                            tessari_chat_infrastructure::plugins::hooks::HookEvent::PostToolUse,
                            working_dir.as_deref().map(PathBuf::from).unwrap_or_else(|| hook_cwd.clone()),
                            hook_mode,
                        );
                        post_in.tool_name = name.to_string();
                        post_in.tool_input_json = arguments.to_string();
                        post_in.tool_output = output.clone();
                        post_in.prompt = turn_prompt_for_tools.clone();
                        post_in.context_tokens = Some(last_prompt_tokens);
                        post_in.context_window_tokens = context_window_tokens;
                        let post_out = hook_handle.fire(chat_id, post_in).await;
                        crate::hook_delivery::deliver_hook_outcome(
                            &post_out,
                            &mut pending_notices,
                            &hook_handle,
                            &chats,
                            chat_id,
                            Some(&sender),
                        )
                        .await;
                    }
                }

                if cancelled_mid_tools || cancel.load(Ordering::Relaxed) {
                    break;
                }
                if !outcome.calls.is_empty() {
                    if let Some(reason) = guard.end_step() {
                        record_event(&event_log, &log_file, "stream", reason.note().as_str());
                        let _ = append_chat_row(
                            &chats, chat_id, Role::Assistant, reason.note(), 0, 0,
                        )
                        .await;
                        break;
                    }
                    rounds_done = rounds_done.saturating_add(1);
                    if rounds_done >= crate::loop_guard::ABSOLUTE_MAX_ROUNDS {
                        let note = LoopStop::RoundCeiling.note();
                        record_event(&event_log, &log_file, "stream", note.as_str());
                        let _ = append_chat_row(&chats, chat_id, Role::Assistant, note, 0, 0).await;
                        break;
                    }
                }
                if outcome.unread {
                    match guard.request_recovery(true) {
                        RecoveryDecision::Nudge(text) => pending_notices.push(text),
                        RecoveryDecision::Stop(reason) => {
                            let note = reason.note();
                            record_event(&event_log, &log_file, "stream", note.as_str());
                            let _ = append_chat_row(&chats, chat_id, Role::Assistant, note, 0, 0).await;
                            break;
                        }
                    }
                }
            }
            record_event(
                &event_log,
                &log_file,
                "stream",
                &format!("reply finished: last prompt {last_prompt_tokens} tokens"),
            );
            // W-X5 context policy: the last round's prompt size against the
            // engine window decides whether the configured action fires.
            if let Some(window) = engine.context_window() {
                let used_pct = u8::try_from(last_prompt_tokens.saturating_mul(100) / window.max(1))
                    .unwrap_or(100);
                let policy = &app_settings.context;
                let threshold = policy.compact_threshold_pct.min(90);
                if used_pct >= 100u8.saturating_sub(threshold) {
                    if policy.action
                        == tessari_chat_ui::app_settings::ContextFillAction::CompactHistory
                    {
                        if !hook_handle.is_empty() {
                            let mut ac_in = crate::hook_runtime::HookEventInput::base(
                                tessari_chat_infrastructure::plugins::hooks::HookEvent::PreCompact,
                                hook_cwd.clone(),
                                hook_mode,
                            )
                            .with_trigger("auto");
                            ac_in.context_tokens = Some(last_prompt_tokens);
                            ac_in.context_window_tokens = window;
                            let ac_out = hook_handle.fire(chat_id, ac_in).await;
                            let mut ac_notes: Vec<String> = Vec::new();
                            crate::hook_delivery::deliver_hook_outcome(
                                &ac_out,
                                &mut ac_notes,
                                &hook_handle,
                                &chats,
                                chat_id,
                                Some(&sender),
                            )
                            .await;
                        }
                        compact_history_for_chat(
                            &chats,
                            &engine,
                            engine_id.clone(),
                            chat_id,
                            model.clone(),
                            usize::from(policy.keep_recent_messages.max(1)),
                            &compactions,
                        )
                        .await;
                    }
                    send(Ok(StreamEvent::ContextFill {
                        used_pct,
                        action: policy.action,
                    }));
                }
            }
            match chats.get_chat(chat_id).await {
                Ok(chat) => send(Ok(StreamEvent::Chat(chat))),
                Err(error) => send(Err(error.to_string())),
            }
        });
        Box::pin(receiver)
    }

    async fn cloud_list(
        &self,
    ) -> std::result::Result<Vec<tessari_chat_ui::cloud_state::CloudProviderRowData>, String> {
        let svc = self.services.cloud_providers.clone();
        let active = self.active.clone();
        bridge(async move {
            let views = svc.list().await.map_err(|e| e.to_string())?;
            let label = active.read().await.label.clone();
            Ok(crate::cloud_bridge::rows_from_views(
                views,
                if label.is_empty() { None } else { Some(&label) },
            ))
        })
        .await
    }

    async fn cloud_save(
        &self,
        form: tessari_chat_ui::cloud_state::CloudProviderFormDraft,
    ) -> std::result::Result<Vec<tessari_chat_ui::cloud_state::CloudProviderRowData>, String> {
        let svc = self.services.cloud_providers.clone();
        let active = self.active.clone();
        bridge(async move {
            let existing = match &form.editing_id {
                Some(id) => Some(
                    svc.get_record(id)
                        .await
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "cloud provider no longer exists".to_string())?,
                ),
                None => None,
            };
            let draft = crate::cloud_bridge::form_to_draft(&form, existing.as_ref())?;
            match &form.editing_id {
                Some(id) => {
                    svc.update(id, draft).await.map_err(|e| e.to_string())?;
                }
                None => {
                    svc.create(draft).await.map_err(|e| e.to_string())?;
                }
            }
            let views = svc.list().await.map_err(|e| e.to_string())?;
            let label = active.read().await.label.clone();
            Ok(crate::cloud_bridge::rows_from_views(
                views,
                if label.is_empty() { None } else { Some(&label) },
            ))
        })
        .await
    }

    async fn cloud_delete(
        &self,
        id: String,
    ) -> std::result::Result<Vec<tessari_chat_ui::cloud_state::CloudProviderRowData>, String> {
        let svc = self.services.cloud_providers.clone();
        let active = self.active.clone();
        bridge(async move {
            svc.delete(&id).await.map_err(|e| e.to_string())?;
            let views = svc.list().await.map_err(|e| e.to_string())?;
            let label = active.read().await.label.clone();
            Ok(crate::cloud_bridge::rows_from_views(
                views,
                if label.is_empty() { None } else { Some(&label) },
            ))
        })
        .await
    }

    async fn cloud_test_connection(
        &self,
        form: tessari_chat_ui::cloud_state::CloudProviderFormDraft,
    ) -> std::result::Result<tessari_chat_ui::cloud_state::CloudTestResultData, String> {
        let svc = self.services.cloud_providers.clone();
        let settings_svc = self.services.settings.clone();
        let mgr = self.server_manager.clone();
        bridge(async move {
            let saved = crate::server_bridge::load_settings(&settings_svc).await;
            let st = mgr.status().await;
            let ports = crate::cloud_bridge::own_server_ports_from(saved.port, st.running, st.port);
            let existing = match &form.editing_id {
                Some(id) => Some(
                    svc.get_record(id)
                        .await
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "cloud provider no longer exists".to_string())?,
                ),
                None => None,
            };
            let input =
                crate::cloud_bridge::fetch_input_from_form(&form, existing.as_ref(), ports)?;
            match tessari_chat_infrastructure::engines::test_connection(&input).await {
                Ok(out) => Ok(crate::cloud_bridge::test_result_from_outcome(out)),
                Err(e) => Err(crate::cloud_bridge::error_string_from_fetch(&e)),
            }
        })
        .await
    }

    async fn cloud_fetch_models(
        &self,
        id: String,
    ) -> std::result::Result<tessari_chat_ui::cloud_state::CloudFetchResultData, String> {
        let svc = self.services.cloud_providers.clone();
        let active = self.active.clone();
        let settings_svc = self.services.settings.clone();
        let mgr = self.server_manager.clone();
        bridge(async move {
            let record = svc
                .get_record(&id)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "cloud provider no longer exists".to_string())?;
            let saved = crate::server_bridge::load_settings(&settings_svc).await;
            let st = mgr.status().await;
            let ports = crate::cloud_bridge::own_server_ports_from(saved.port, st.running, st.port);
            let input = crate::cloud_bridge::fetch_input_from_record(&record, ports);
            match tessari_chat_infrastructure::engines::fetch_models(&input).await {
                Ok(res) if !res.models.is_empty() => {
                    let view = svc
                        .replace_models_cache(&id, res.models)
                        .await
                        .map_err(|e| e.to_string())?;
                    let count = view.models_cache.len();
                    let views = svc.list().await.map_err(|e| e.to_string())?;
                    let label = active.read().await.label.clone();
                    let rows = crate::cloud_bridge::rows_from_views(
                        views,
                        if label.is_empty() { None } else { Some(&label) },
                    );
                    let status_text = if res.pagination_truncated {
                        format!(
                            "Fetched {count} models (page limit reached; further pages omitted)"
                        )
                    } else {
                        format!("Fetched {count} models")
                    };
                    Ok(tessari_chat_ui::cloud_state::CloudFetchResultData {
                        rows,
                        model_count: count,
                        pagination_truncated: res.pagination_truncated,
                        status_text,
                    })
                }
                Ok(res) => {
                    let views = svc.list().await.map_err(|e| e.to_string())?;
                    let label = active.read().await.label.clone();
                    let rows = crate::cloud_bridge::rows_from_views(
                        views,
                        if label.is_empty() { None } else { Some(&label) },
                    );
                    Ok(tessari_chat_ui::cloud_state::CloudFetchResultData {
                        rows,
                        model_count: record.models_cache.len(),
                        pagination_truncated: res.pagination_truncated,
                        status_text: "Provider returned 0 models; kept existing model list"
                            .to_string(),
                    })
                }
                Err(e) => Err(crate::cloud_bridge::error_string_from_fetch(&e)),
            }
        })
        .await
    }

    async fn cloud_connect(
        &self,
        id: String,
        model_id: String,
    ) -> std::result::Result<String, String> {
        let svc = self.services.cloud_providers.clone();
        let active = self.active.clone();
        let settings_svc = self.services.settings.clone();
        let mgr = self.server_manager.clone();
        let event_log = self.event_log.clone();
        let log_file = self.log_file.clone();
        bridge(async move {
            let model_id = model_id.trim().to_string();
            if model_id.is_empty() {
                return Err("model id is required".to_string());
            }
            let record = svc
                .get_record(&id)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "cloud provider not found".to_string())?;
            let context_window = crate::cloud_bridge::cloud_context_window_for_model(
                &record.models_cache,
                &record.preset_id,
                &model_id,
            );
            let saved = crate::server_bridge::load_settings(&settings_svc).await;
            let st = mgr.status().await;
            let ports = crate::cloud_bridge::own_server_ports_from(saved.port, st.running, st.port);
            let engine_id = EngineId::new(format!("cloud-{id}"));
            let engine: std::sync::Arc<dyn tessari_chat_core::engines::Engine> =
                match record.protocol_family {
                    tessari_chat_types::ProtocolFamily::OpenaiChatCompletions => {
                        let e = tessari_chat_infrastructure::engines::CloudOpenAiEngine::new(
                            engine_id.clone(),
                            record.base_url.clone(),
                            model_id.clone(),
                            record.api_key.clone(),
                            record.custom_headers.clone(),
                            &ports,
                        )
                        .map_err(|err| err.to_string())?;
                        let e = match context_window {
                            Some(w) => e.with_context_window(w),
                            None => e,
                        };
                        std::sync::Arc::new(e)
                    }
                    tessari_chat_types::ProtocolFamily::AnthropicMessages => {
                        let e = tessari_chat_infrastructure::engines::CloudAnthropicEngine::new(
                            engine_id.clone(),
                            record.base_url.clone(),
                            model_id.clone(),
                            record.api_key.clone(),
                            record.custom_headers.clone(),
                            &ports,
                        )
                        .map_err(|err| err.to_string())?;
                        let e = match context_window {
                            Some(w) => e.with_context_window(w),
                            None => e,
                        };
                        std::sync::Arc::new(e)
                    }
                };
            let label = format!("{} / {}", record.display_name, model_id);
            let mut slot = active.write().await;
            slot.engine = Some(engine);
            slot.id = engine_id;
            slot.label = label.clone();
            drop(slot);
            record_event(
                &event_log,
                &log_file,
                "load",
                &format!("connected cloud model {label}"),
            );
            Ok(label)
        })
        .await
    }
}

fn request_model_name(active_label: &str, fallback: &str) -> String {
    let label = active_label.trim();
    if label.is_empty() {
        fallback.to_string()
    } else {
        label.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        request_model_name, run_user_question_bridge, skills_context_note_for_entries,
        PendingUserQuestion, StreamEvent,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tessari_chat_infrastructure::tools::SkillEntry;
    use tessari_chat_ui::{UserQuestionAnswer, UserQuestionItem};

    fn bridge_questions() -> Vec<UserQuestionItem> {
        vec![UserQuestionItem {
            id: "q1".to_string(),
            question: "Pick one".to_string(),
            header: None,
            options: Vec::new(),
            multi_select: false,
        }]
    }

    fn run_rt<Fut: std::future::Future>(fut: Fut) -> Fut::Output {
        // bgv-allow(current-thread): isolated test runtime driving one bridge future
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime builds");
        rt.block_on(fut)
    }

    async fn await_slot_armed(slot: &tokio::sync::Mutex<Option<PendingUserQuestion>>) -> bool {
        for _ in 0..100_000 {
            {
                let guard = slot.lock().await;
                if guard.is_some() {
                    return true;
                }
            }
            tokio::task::yield_now().await;
        }
        false
    }

    #[test]
    fn user_question_bridge_delivers_answers_and_clears_slot() {
        run_rt(async {
            let slot: Arc<tokio::sync::Mutex<Option<PendingUserQuestion>>> =
                Arc::new(tokio::sync::Mutex::new(None));
            let cancel = AtomicBool::new(false);
            let seen: Arc<std::sync::Mutex<Vec<String>>> =
                Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen_in = seen.clone();
            let send = move |ev: std::result::Result<StreamEvent, String>| {
                if let Ok(StreamEvent::UserQuestion(prompt)) = ev {
                    if let Ok(mut ids) = seen_in.lock() {
                        ids.push(prompt.id);
                    }
                }
            };
            let slot_driver = slot.clone();
            let driver = tokio::spawn(async move {
                if !await_slot_armed(&slot_driver).await {
                    return false;
                }
                for _ in 0..100_000 {
                    let taken = { slot_driver.lock().await.take() };
                    if let Some((_, tx)) = taken {
                        let _ = tx.send(vec![UserQuestionAnswer {
                            id: "q1".to_string(),
                            selected: vec!["A".to_string()],
                            custom: Some("hi".to_string()),
                        }]);
                        return true;
                    }
                    tokio::task::yield_now().await;
                }
                false
            });
            let out = tokio::time::timeout(
                std::time::Duration::from_millis(2000),
                run_user_question_bridge(&slot, "uq-t1", bridge_questions(), &send, &cancel),
            )
            .await
            .expect("bridge finishes within budget");
            assert!(driver.await.expect("driver task joins"));
            assert_eq!(
                out,
                r#"{"answers":[{"id":"q1","selected":["A"],"custom":"hi"}]}"#
            );
            assert!(slot.lock().await.is_none(), "slot cleared after answer");
            let ids = seen.lock().map(|v| v.clone()).unwrap_or_default();
            assert_eq!(ids, vec!["uq-t1".to_string()], "prompt event emitted once");
        });
    }

    #[test]
    fn user_question_bridge_aborts_on_cancel_and_clears_slot() {
        run_rt(async {
            let slot: Arc<tokio::sync::Mutex<Option<PendingUserQuestion>>> =
                Arc::new(tokio::sync::Mutex::new(None));
            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_driver = cancel.clone();
            let slot_driver = slot.clone();
            let driver = tokio::spawn(async move {
                if await_slot_armed(&slot_driver).await {
                    cancel_driver.store(true, Ordering::SeqCst);
                    true
                } else {
                    false
                }
            });
            let send = |_ev: std::result::Result<StreamEvent, String>| {};
            let out = tokio::time::timeout(
                std::time::Duration::from_millis(2000),
                run_user_question_bridge(&slot, "uq-t2", bridge_questions(), &send, &cancel),
            )
            .await
            .expect("cancel must end bridge promptly, never hang");
            assert!(driver.await.expect("driver joins"));
            assert_eq!(
                out,
                "error: ask_user_question was aborted before the user answered"
            );
            assert!(slot.lock().await.is_none(), "slot cleared after cancel");
        });
    }

    #[test]
    fn user_question_bridge_aborts_when_sender_dropped() {
        run_rt(async {
            let slot: Arc<tokio::sync::Mutex<Option<PendingUserQuestion>>> =
                Arc::new(tokio::sync::Mutex::new(None));
            let cancel = AtomicBool::new(false);
            let slot_driver = slot.clone();
            let driver = tokio::spawn(async move {
                if !await_slot_armed(&slot_driver).await {
                    return false;
                }
                let taken = { slot_driver.lock().await.take() };
                taken.is_some()
            });
            let send = |_ev: std::result::Result<StreamEvent, String>| {};
            let out = tokio::time::timeout(
                std::time::Duration::from_millis(2000),
                run_user_question_bridge(&slot, "uq-t3", bridge_questions(), &send, &cancel),
            )
            .await
            .expect("dropped sender must end bridge promptly");
            assert!(driver.await.expect("driver joins"));
            assert_eq!(
                out,
                "error: ask_user_question was aborted before the user answered"
            );
            assert!(slot.lock().await.is_none());
        });
    }

    #[test]
    fn skills_note_renders_dsh_available_skills_catalog() {
        let entries = vec![
            SkillEntry {
                name: "review".to_string(),
                description: "Reviews code".to_string(),
                folder: std::path::PathBuf::from("skills/review"),
            },
            SkillEntry {
                name: "notes".to_string(),
                description: "Note taking".to_string(),
                folder: std::path::PathBuf::from("/opt/notes"),
            },
        ];
        let note = skills_context_note_for_entries(&entries);
        assert!(note.contains("<system-reminder>"), "{note}");
        assert!(note.contains("<available_skills>"), "{note}");
        assert!(note.contains("- `review`: Reviews code"), "{note}");
        assert!(note.contains("- `notes`: Note taking"), "{note}");
        assert!(
            note.contains("call the `skill` tool with the exact skill name"),
            "{note}"
        );
        assert!(
            note.contains("read_skill_ref"),
            "mentions reference reading: {note}"
        );
        assert!(
            !note.contains("read the SKILL.md in a skill's folder"),
            "no filesystem-probing hint: {note}"
        );
    }

    #[test]
    fn every_offered_tool_schema_has_a_specific_monochrome_svg_icon() {
        let specs = tessari_chat_infrastructure::tools::tool_specs();
        assert_eq!(specs.len(), 39);
        for spec in specs {
            let stem = tessari_chat_ui::tool_icons::icon_asset_for_tool(&spec.name);
            assert_ne!(stem, "tool", "{} must map to a specific icon", spec.name);
            let svg = std::str::from_utf8(tessari_chat_ui::tool_icons::tool_icon_bytes(&spec.name))
                .expect("utf8 svg");
            assert!(svg.contains(r#"viewBox="0 0 24 24""#));
            assert!(svg.contains(r#"stroke="currentColor""#));
            assert!(!svg.contains('#'));
        }
    }

    #[test]
    fn request_model_uses_loaded_model_label_not_chat_title() {
        assert_eq!(
            request_model_name("qwen4-35b-a3b-compact", "fallback-model"),
            "qwen4-35b-a3b-compact"
        );
        assert_eq!(
            request_model_name("   ", "fallback-model"),
            "fallback-model"
        );
        assert_ne!(
            request_model_name("loaded-label", "Привет! Загрузи пож"),
            "Привет! Загрузи пож"
        );
    }
}

#[cfg(test)]
mod todo_tests {
    use super::parse_todo_tasks;

    #[test]
    fn parses_task_checklist_arguments() {
        let tasks = parse_todo_tasks(
            r#"{"tasks":[{"content":"scan folder","status":"done"},{"content":"write summary","status":"pending"}]}"#,
        );
        assert_eq!(tasks.len(), 2);
        assert!(tasks[0].done);
        assert!(!tasks[1].done);
        assert_eq!(tasks[1].content, "write summary");
        assert!(parse_todo_tasks("not json").is_empty());
        assert!(parse_todo_tasks(r#"{"tasks":"nope"}"#).is_empty());
        assert!(parse_todo_tasks(r#"{"tasks":"nope"}"#).is_empty());
    }

    #[test]
    fn parses_dsh_todos_completed_in_progress_pending_statuses() {
        let tasks = parse_todo_tasks(
            r#"{"todos":[{"content":"scan","status":"completed"},{"content":"build","status":"in_progress"},{"content":"test","status":"pending"}]}"#,
        );
        assert_eq!(tasks.len(), 3);
        assert!(tasks[0].done, "completed maps to done=true");
        assert!(!tasks[1].done, "in_progress maps to done=false");
        assert!(!tasks[2].done, "pending maps to done=false");
        assert_eq!(tasks[1].content, "build");
    }
}

#[cfg(test)]
mod load_routing_tests {
    use super::{newest_registry_binary, parse_supported_efforts, route_load, LoadRoute};

    #[test]
    fn parses_supported_effort_levels_from_rejection() {
        // LM Studio/llama.cpp shape, seen in the wild 2026-12-23.
        let error = r#"400 Bad Request: {"error":{"code":400,"message":"reasoning_effort \"high\" is not supported by the chat template, supported levels: low, medium, xhigh","type":"invalid_request_error"}}"#;
        assert_eq!(
            parse_supported_efforts(error),
            Some(vec![
                "low".to_string(),
                "medium".to_string(),
                "xhigh".to_string()
            ])
        );
        // Any other error must not parse.
        assert_eq!(parse_supported_efforts("500 boom"), None);
        assert_eq!(parse_supported_efforts("supported levels:"), None);
        // Qwen4 template rejection text (terminal/serve/qwen4 chat_template.jinja).
        let qwen4 = r#"500 Internal Server Error: {"error":{"message":"Jinja Exception: Unexpected reasoning effort medium. Supported efforts are xhigh, high, low and off."}}"#;
        assert_eq!(
            parse_supported_efforts(qwen4),
            Some(vec![
                "xhigh".to_string(),
                "high".to_string(),
                "low".to_string(),
                "off".to_string()
            ])
        );
    }

    #[test]
    fn turbo_kv_settings_round_trip_strings_and_hint() {
        use tessari_chat_core::engines::CacheType;
        let base = tessari_chat_storage::model_settings::ModelSettingsRecord {
            model_path: "/tmp/model.gguf".to_string(),
            preset: "balanced".to_string(),
            context_k: 16,
            gpu_layers: "all".to_string(),
            threads: 0,
            mlock: false,
            draft_model_path: None,
            draft_max_tokens: 3,
            cache_k: "turbo3".to_string(),
            cache_v: "turbo3".to_string(),
            flash_attn: false,
            ssd_spill: true,
            moe_cache_mib: 0,
            experts_in_ram: false,
            drafting: "mtp".to_string(),
        };
        let s3 = super::settings_from_record(base.clone()).expect("turbo3 record accepted");
        assert_eq!(s3.kv_cache, CacheType::Turbo3);
        assert_eq!(super::cache_flag(s3.kv_cache), "turbo3");

        let mut t4 = base.clone();
        t4.cache_k = "turbo4".to_string();
        t4.cache_v = "turbo4".to_string();
        let s4 = super::settings_from_record(t4).expect("turbo4 record accepted");
        assert_eq!(s4.kv_cache, CacheType::Turbo4);
        assert_eq!(super::cache_flag(s4.kv_cache), "turbo4");

        let mut unknown = base;
        unknown.cache_k = "turbo9".to_string();
        assert!(super::settings_from_record(unknown).is_none());

        assert!(super::turbo_kv_failure_hint(true).contains("TurboQuant"));
        assert!(super::turbo_kv_failure_hint(false).is_empty());
    }

    #[test]
    fn routes_gguf_to_llamacpp() {
        assert_eq!(
            route_load(std::path::Path::new("/models/model.GGUF")).unwrap(),
            LoadRoute::LlamaCpp
        );
    }

    #[test]
    fn routes_safetensors_and_dirs_to_mlx() {
        assert_eq!(
            route_load(std::path::Path::new("/models/weights.safetensors")).unwrap(),
            LoadRoute::Mlx
        );
        // Directory detection asks the filesystem: use a real one.
        let dir = std::env::temp_dir().join(format!("tessari-mlx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(route_load(&dir).unwrap(), LoadRoute::Mlx);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn routes_strata_packs_to_strata() {
        assert_eq!(
            route_load(std::path::Path::new("/models/pack.strata")).unwrap(),
            LoadRoute::Strata
        );
        assert_eq!(
            route_load(std::path::Path::new("/models/PACK.STRATA")).unwrap(),
            LoadRoute::Strata
        );
    }

    #[test]
    fn refuses_unknown_formats() {
        assert!(route_load(std::path::Path::new("/models/model.bin")).is_err());
    }

    #[test]
    fn registry_picks_highest_tag() {
        let root = std::env::temp_dir().join(format!("tessari-engines-{}", std::process::id()));
        let bin_a = root.join("llama.cpp/b13494/bin");
        let bin_b = root.join("llama.cpp/b13638/bin");
        std::fs::create_dir_all(&bin_a).unwrap();
        std::fs::create_dir_all(&bin_b).unwrap();
        std::fs::write(bin_a.join("llama-server"), b"").unwrap();
        std::fs::write(bin_b.join("llama-server"), b"").unwrap();
        let picked = newest_registry_binary(&root, "llama.cpp").unwrap();
        assert!(picked.ends_with("b13638/bin/llama-server"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
#[path = "server_tools_tests.rs"]
mod server_tools_tests;

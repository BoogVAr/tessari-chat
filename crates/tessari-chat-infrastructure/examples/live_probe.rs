//! Throwaway: sends the exact failing request through OUR OpenAI engine
//! against the live server — isolates our HTTP/SSE layer from the server.

use futures::StreamExt as _;
use tessari_chat_core::chats::{ChatMessage, Role};
use tessari_chat_core::engines::{ChatRequest, Engine};
use tessari_chat_types::{ChatId, MessageId};

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let skills_note = "Available skills (SKILL.md paths):\nbgv-using-framework — Use at the beginning of engineering or research tasks to route work through BGV governance, gates, and the correct workflow skills. [custom] /opt/work/code/ai-agent-framework/skills/bgv-using-framework";
    let a1 = "Привет! Вот список моих инструментов:\n\n**Работа с файлами:**\n- `list_files` — список файлов и папок в директории\n- `read_file` — чтение всего текста файла (до 2 МБ)\n- `read_lines` — чтение диапазона строк\n- `head_file` / `tail_file` — первые/последние строки файла\n- `count_lines` — подсчёт строк\n- `file_info` — тип, размер, дата изменения файла\n- `file_exists` — проверка существования пути\n- `write_file` / `append_file` / `edit_file` — запись, добавление, замена текста\n- `create_dir` / `delete_file` / `move_file` / `copy_file` — создание, удаление, перенос, копирование\n- `find_files` — поиск файлов по имени (фрагмент)\n- `search_in_files` — поиск по содержимому файлов\n- `dir_tree` — дерево директории\n- `list_recent` — недавно изменённые файлы\n- `dir_size` — размер директории\n- `diff_files` — сравнение файлов";
    let chat = ChatId::new();
    let now = std::time::SystemTime::now();
    let mk = |role, text: &str| {
        ChatMessage::new(MessageId::new(), chat, role, text.to_string(), now).expect("m")
    };
    let messages = vec![
        mk(Role::System, skills_note),
        mk(Role::User, "Привет! Какие тулы у тебя есть?"),
        mk(Role::Assistant, a1),
        mk(Role::User, "Отчисти рабочую папку"),
    ];
    let tools = tessari_chat_infrastructure::tools::tool_specs();
    let mut request = ChatRequest::new(
        chat,
        tessari_chat_types::EngineId::new("embedded"),
        messages,
        "Привет! Какие тулы у тебя есть?".to_string(),
    )
    .expect("request");
    request = request.with_tools(tools);
    request = request.with_effort(Some(tessari_chat_core::engines::ReasoningEffort::XHigh));
    let engine = tessari_chat_infrastructure::engines::OpenAiCompatibleEngine::new(
        tessari_chat_types::EngineId::new("embedded"),
        "http://127.0.0.1:47931/v1",
        "probe",
    )
    .expect("engine");
    let mut stream = engine.stream_chat(request);
    let mut tokens = 0usize;
    let mut reasoning = 0usize;
    let mut tool_calls = 0usize;
    let mut usage = 0u64;
    let mut errors = 0usize;
    while let Some(event) = stream.next().await {
        match event {
            Ok(tessari_chat_core::engines::EngineEvent::Token { delta }) => tokens += delta.len(),
            Ok(tessari_chat_core::engines::EngineEvent::Reasoning { delta }) => {
                reasoning += delta.len()
            }
            Ok(tessari_chat_core::engines::EngineEvent::ToolCall { name, .. }) => {
                tool_calls += 1;
                println!("TOOL CALL: {name}");
            }
            Ok(tessari_chat_core::engines::EngineEvent::Usage { prompt_tokens, .. }) => {
                usage = prompt_tokens
            }
            Ok(tessari_chat_core::engines::EngineEvent::Done) => println!("DONE"),
            Ok(tessari_chat_core::engines::EngineEvent::FinishReason { reason }) => {
                println!("FINISH: {reason}")
            }
            Ok(tessari_chat_core::engines::EngineEvent::UnreadToolCall) => {
                println!("UNREAD TOOL CALL")
            }
            Ok(tessari_chat_core::engines::EngineEvent::ToolDraft { name, bytes, .. }) => {
                println!("TOOL DRAFT {name} {bytes}B");
            }
            Err(error) => {
                errors += 1;
                println!("ERROR: {error}");
            }
        }
    }
    println!("SUMMARY tokens={tokens} reasoning={reasoning} tool_calls={tool_calls} usage_prompt={usage} errors={errors}");
}

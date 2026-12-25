//! Integration catalog, binary detection and manual guide data.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationInfo {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub kind: String,
    pub detect_bin: String,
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

struct Seed {
    id: &'static str,
    name: &'static str,
    tagline: &'static str,
    kind: &'static str,
    detect_bin: &'static str,
    docs_url: &'static str,
    configurable: bool,
    requires_model: bool,
    min_context: u64,
    endpoint_with_prefix: bool,
}

const SEEDS: [Seed; 9] = [
    Seed {
        id: "claude-code",
        name: "Claude Code",
        tagline: "Anthropic's terminal coding agent (writes settings.json env keys with backup).",
        kind: "coding",
        detect_bin: "claude",
        docs_url: "https://docs.anthropic.com/en/docs/claude-code",
        configurable: true,
        requires_model: false,
        min_context: 32768,
        endpoint_with_prefix: false,
    },
    Seed {
        id: "codex",
        name: "Codex CLI",
        tagline: "OpenAI's coding CLI (writes a separate tessari-chat profile, never config.toml).",
        kind: "coding",
        detect_bin: "codex",
        docs_url: "https://github.com/openai/codex",
        configurable: true,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: true,
    },
    Seed {
        id: "goose",
        name: "Goose",
        tagline: "Block's open-source AI agent that runs, edits, and tests code.",
        kind: "coding",
        detect_bin: "goose",
        docs_url: "https://block.github.io/goose/",
        configurable: false,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: false,
    },
    Seed {
        id: "kilo",
        name: "Kilo Code",
        tagline: "Open-source coding agent supporting OpenAI-compatible endpoints.",
        kind: "coding",
        detect_bin: "kilo",
        docs_url: "https://kilo.ai/docs",
        configurable: false,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: true,
    },
    Seed {
        id: "cline",
        name: "Cline CLI",
        tagline: "Autonomous coding CLI with OpenAI-compatible provider settings.",
        kind: "coding",
        detect_bin: "cline",
        docs_url: "https://docs.cline.bot/cline-cli/getting-started",
        configurable: false,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: true,
    },
    Seed {
        id: "opencode",
        name: "OpenCode",
        tagline: "Open-source coding agent with custom provider configuration.",
        kind: "coding",
        detect_bin: "opencode",
        docs_url: "https://opencode.ai",
        configurable: false,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: true,
    },
    Seed {
        id: "pi",
        name: "Pi",
        tagline: "Coding agent supporting custom model providers and endpoints.",
        kind: "coding",
        detect_bin: "pi",
        docs_url: "https://github.com/earendil-works/pi",
        configurable: false,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: true,
    },
    Seed {
        id: "hermes",
        name: "Hermes Agent",
        tagline: "Nous Research agent requiring at least a 64K context window.",
        kind: "assistant",
        detect_bin: "hermes",
        docs_url: "https://github.com/NousResearch/hermes-agent",
        configurable: false,
        requires_model: true,
        min_context: 65536,
        endpoint_with_prefix: true,
    },
    Seed {
        id: "zed",
        name: "Zed",
        tagline: "Editor with openai_compatible provider settings in settings.json.",
        kind: "editor",
        detect_bin: "zed",
        docs_url: "https://zed.dev/docs/ai/llm-providers",
        configurable: false,
        requires_model: true,
        min_context: 32768,
        endpoint_with_prefix: true,
    },
];

pub fn min_context_for(tool_id: &str) -> Option<u64> {
    SEEDS
        .iter()
        .find(|s| s.id == tool_id)
        .map(|s| s.min_context)
}

pub fn is_configurable_tool(tool_id: &str) -> bool {
    SEEDS.iter().any(|s| s.id == tool_id && s.configurable)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn detect_bin_in_dirs(bin_name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if bin_name.is_empty() || bin_name.contains('/') {
        return None;
    }
    dirs.iter()
        .map(|d| d.join(bin_name))
        .find(|candidate| is_executable_file(candidate))
}

pub fn detect_bin_on_system(bin_name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local").join("bin"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    detect_bin_in_dirs(bin_name, &dirs)
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn guide_data(
    id: &str,
    bare_url: &str,
    base_url: &str,
    prefix: &str,
    model: &str,
    key_or_tessari: &str,
    docs_url: &str,
) -> (Vec<String>, String) {
    if id == "goose" {
        let clean_pref = prefix.trim_matches('/');
        let snippet = [
            "export GOOSE_PROVIDER='openai'".to_string(),
            format!("export GOOSE_MODEL={}", sh_quote(model)),
            format!("export OPENAI_HOST={}", sh_quote(bare_url)),
            format!(
                "export OPENAI_BASE_PATH={}",
                sh_quote(&format!("{clean_pref}/chat/completions"))
            ),
            format!("export OPENAI_API_KEY={}", sh_quote(key_or_tessari)),
        ]
        .join("\n");
        let steps = vec![
            "Export the five Goose environment variables shown below in the shell where you launch Goose.".to_string(),
            format!("GOOSE_PROVIDER=openai and OPENAI_HOST={bare_url} point Goose at this server."),
            format!("OPENAI_BASE_PATH is the chat completions path without leading slash ({clean_pref}/chat/completions)."),
            format!("Official Goose setup docs: {docs_url}."),
        ];
        return (steps, snippet);
    }
    if id == "zed" {
        let snippet = format!(
            "\"language_models\": {{ \"openai_compatible\": {{ \"Tessari Chat\": {{ \"api_url\": \"{base_url}\", \"available_models\": [{{ \"name\": \"{model}\", \"max_tokens\": 32768 }}] }} }} }}"
        );
        let steps = vec![
            "Open Zed settings.json (Command Palette -> zed: open settings).".to_string(),
            format!("Add or merge the language_models.openai_compatible entry shown below (api_url = {base_url})."),
            "Restart Zed or open a new thread and select Tessari Chat as the model provider.".to_string(),
            format!("If Tessari Chat has an API key set, enter it when Zed prompts (docs: {docs_url})."),
        ];
        return (steps, snippet);
    }
    let steps = vec![
        format!("Open {id} provider settings and choose an OpenAI-compatible provider type."),
        format!("Set the OpenAI base URL (with prefix) to: {base_url}"),
        format!(
            "Set model id to: {model}. Set API key to: {}",
            if key_or_tessari == "tessari" {
                "any non-empty string (server has no key)"
            } else {
                "your Tessari Chat server API key"
            }
        ),
        format!("Official documentation: {docs_url}."),
    ];
    (steps, format!("base_url = {base_url}\nmodel = {model}"))
}

pub struct CatalogContext<'a> {
    pub bare_url: &'a str,
    pub base_url: &'a str,
    pub prefix: &'a str,
    pub model: Option<&'a str>,
    pub api_key: Option<&'a str>,
    pub claude_connected: bool,
    pub codex_connected: bool,
    pub detect: &'a dyn Fn(&str) -> bool,
}

pub fn build_catalog(ctx: &CatalogContext<'_>) -> Vec<IntegrationInfo> {
    let bare_url = ctx.bare_url;
    let base_url = ctx.base_url;
    let prefix = ctx.prefix;
    let model = ctx.model;
    let api_key = ctx.api_key;
    let detect = ctx.detect;
    let model_str = model.unwrap_or("<load-a-model-first>");
    let key_str = api_key.filter(|k| !k.is_empty()).unwrap_or("tessari");
    SEEDS
        .iter()
        .map(|s| {
            let (steps, guide_snippet) = guide_data(
                s.id, bare_url, base_url, prefix, model_str, key_str, s.docs_url,
            );
            let connected = match s.id {
                "claude-code" => ctx.claude_connected,
                "codex" => ctx.codex_connected,
                _ => false,
            };
            IntegrationInfo {
                id: s.id.to_string(),
                name: s.name.to_string(),
                tagline: s.tagline.to_string(),
                kind: s.kind.to_string(),
                detect_bin: s.detect_bin.to_string(),
                docs_url: s.docs_url.to_string(),
                configurable: s.configurable,
                requires_model: s.requires_model,
                min_context: s.min_context,
                endpoint_with_prefix: s.endpoint_with_prefix,
                detected: detect(s.detect_bin),
                connected,
                steps,
                guide_snippet,
            }
        })
        .collect()
}

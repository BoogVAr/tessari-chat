//! Static C1-verified featured cloud provider presets (12 featured units).
//!
//! Every base URL traces to the C1 fidelity matrix (Atomic registry or official
//! vendor docs pinned 2026-12-25). Kimi subscription and Kimi pay-per-token
//! platform are never conflated onto one URL.

use crate::cloud::{CloudPreset, CuratedModelSeed, KeyCheck, ProtocolFamily};

const KIMI_SUB_CURATED: &[CuratedModelSeed] = &[
    CuratedModelSeed {
        id: "k3.2-flash",
        label: "K3.2 Flash (Subscription)",
        context_length: Some(1_048_576),
    },
    CuratedModelSeed {
        id: "k3.1-pro",
        label: "K3.1 Pro (Subscription)",
        context_length: Some(262_144),
    },
    CuratedModelSeed {
        id: "k3.1-pro-highspeed",
        label: "K3.1 Pro Highspeed (Subscription)",
        context_length: None,
    },
    CuratedModelSeed {
        id: "k3",
        label: "K3 (Subscription)",
        context_length: Some(262_144),
    },
    CuratedModelSeed {
        id: "k3-256k",
        label: "K3 256K (Subscription)",
        context_length: Some(262_144),
    },
    CuratedModelSeed {
        id: "kimi-for-coding",
        label: "Kimi For Coding (Subscription)",
        context_length: Some(1_048_576),
    },
    CuratedModelSeed {
        id: "kimi-for-coding-highspeed",
        label: "Kimi For Coding Highspeed (Subscription)",
        context_length: Some(262_144),
    },
];

const KIMI_SUB_HINT: &str = "Subscription plan (Kimi Code / Kimi membership), separate from pay-per-token. Keys are created in the Kimi Code Console. Overseas default https://api.kimi.ai/coding/v1; China alternative https://api.kimi.com/coding/v1 (use a key from the matching region console). Tier can allow larger context on some plans.";
const MOONSHOT_HINT: &str = "Pay-per-token platform (Moonshot open platform), separate from Kimi Code subscriptions. Global https://api.moonshot.ai/v1 uses platform.kimi.ai keys; China https://api.moonshot.cn/v1 uses platform.kimi.com keys - keys cannot be mixed across domains.";
const OPENROUTER_HINT: &str = "OpenRouter routes to many upstream text models. Manage keys and credit limits in your OpenRouter account; chat requests go to https://openrouter.ai/api/v1/chat/completions.";
const QWEN_HINT: &str = "International default https://dashscope-intl.aliyuncs.com/compatible-mode/v1; China mainland alternative https://dashscope.aliyuncs.com/compatible-mode/v1 (use a DashScope key from the matching console).";
const MINIMAX_HINT: &str = "Global default https://api.minimax.io/v1; China alternative https://api.minimaxi.com/v1 (note the minimaxi domain for China accounts).";
const STANDARD_HINT: &str = "API key is sent in the provider auth headers only to your configured Base URL. You can override Base URL for a compatible gateway or proxy.";

/// Featured 12 presets in explicit C1 Table D order (mandatory three first).
pub static CLOUD_FEATURED_PRESETS: &[CloudPreset] = &[
    CloudPreset {
        id: "openrouter",
        display_name: "OpenRouter",
        short_label: "OpenRouter",
        default_base_url: "https://openrouter.ai/api/v1",
        alt_base_urls: &[],
        region_hint: OPENROUTER_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: Some(KeyCheck::Path("/key")),
        curated_models: &[],
    },
    CloudPreset {
        id: "kimi-subscription",
        display_name: "Kimi (Subscription / Kimi Code)",
        short_label: "Kimi (Subscription)",
        default_base_url: "https://api.kimi.ai/coding/v1",
        alt_base_urls: &["https://api.kimi.com/coding/v1"],
        region_hint: KIMI_SUB_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: false,
        key_check: None,
        curated_models: KIMI_SUB_CURATED,
    },
    CloudPreset {
        id: "moonshot",
        display_name: "Kimi (Platform / pay per token)",
        short_label: "Kimi (Platform)",
        default_base_url: "https://api.moonshot.ai/v1",
        alt_base_urls: &["https://api.moonshot.cn/v1"],
        region_hint: MOONSHOT_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "openai",
        display_name: "OpenAI",
        short_label: "OpenAI",
        default_base_url: "https://api.openai.com/v1",
        alt_base_urls: &[],
        region_hint: STANDARD_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "anthropic",
        display_name: "Anthropic",
        short_label: "Anthropic",
        default_base_url: "https://api.anthropic.com/v1",
        alt_base_urls: &[],
        region_hint: STANDARD_HINT,
        protocol_family: ProtocolFamily::AnthropicMessages,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "gemini",
        display_name: "Gemini (OpenAI-compatible)",
        short_label: "Gemini",
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        alt_base_urls: &[],
        region_hint: STANDARD_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "deepseek",
        display_name: "DeepSeek",
        short_label: "DeepSeek",
        default_base_url: "https://api.deepseek.com/v1",
        alt_base_urls: &[],
        region_hint: STANDARD_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "groq",
        display_name: "Groq",
        short_label: "Groq",
        default_base_url: "https://api.groq.com/openai/v1",
        alt_base_urls: &[],
        region_hint: STANDARD_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "xai",
        display_name: "xAI",
        short_label: "xAI",
        default_base_url: "https://api.x.ai/v1",
        alt_base_urls: &[],
        region_hint: STANDARD_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "mistral",
        display_name: "Mistral",
        short_label: "Mistral",
        default_base_url: "https://api.mistral.ai/v1",
        alt_base_urls: &[],
        region_hint: STANDARD_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "qwen",
        display_name: "Qwen (DashScope)",
        short_label: "Qwen",
        default_base_url: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        alt_base_urls: &["https://dashscope.aliyuncs.com/compatible-mode/v1"],
        region_hint: QWEN_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
    CloudPreset {
        id: "minimax",
        display_name: "MiniMax",
        short_label: "MiniMax",
        default_base_url: "https://api.minimax.io/v1",
        alt_base_urls: &["https://api.minimaxi.com/v1"],
        region_hint: MINIMAX_HINT,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        key_check: None,
        curated_models: &[],
    },
];

/// Returns the 12 featured presets in fixed deterministic order.
pub fn cloud_preset_catalog() -> &'static [CloudPreset] {
    CLOUD_FEATURED_PRESETS
}

/// Looks up a featured preset by exact `preset_id` (`custom` returns `None`).
pub fn cloud_preset(preset_id: &str) -> Option<&'static CloudPreset> {
    CLOUD_FEATURED_PRESETS.iter().find(|p| p.id == preset_id)
}

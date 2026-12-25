//! Storage-level Kimi subscription listing/family and URL normalization tests.

use tessari_chat_types::{CloudProviderDraft, ProtocolFamily};

use super::tests::{test_service, unwrap_ok};

#[tokio::test]
async fn kimi_subscription_storage_lists_models_and_accepts_family_choice() {
    let svc = test_service().await;
    let mut d = CloudProviderDraft::for_preset("kimi-subscription");
    d.api_key = "kimi-sub-key-123".to_string();
    d.base_url = "https://api.kimi.ai/coding/".to_string();
    let v = unwrap_ok(svc.create(d.clone()).await);
    assert!(
        v.supports_model_listing,
        "kimi-subscription pulls models from provider"
    );
    assert_eq!(
        v.base_url, "https://api.kimi.ai/coding/v1",
        "Anthropic-style /coding/ root normalized to /coding/v1 wire base"
    );
    assert_eq!(v.protocol_family, ProtocolFamily::OpenaiChatCompletions);
    assert_eq!(
        v.models_cache.first().map(|m| m.id.as_str()),
        Some("k3.2-flash")
    );

    d.protocol_family = ProtocolFamily::AnthropicMessages;
    let v2 = unwrap_ok(svc.update(&v.id, d).await);
    assert_eq!(
        v2.protocol_family,
        ProtocolFamily::AnthropicMessages,
        "Kimi subscription can be used in Anthropic Messages format too"
    );
}

#[tokio::test]
async fn kimi_subscription_other_presets_keep_fixed_preset_family() {
    let svc = test_service().await;
    let mut d = CloudProviderDraft::for_preset("openrouter");
    d.api_key = "or-key-123".to_string();
    d.protocol_family = ProtocolFamily::AnthropicMessages;
    let v = unwrap_ok(svc.create(d).await);
    assert_eq!(
        v.protocol_family,
        ProtocolFamily::OpenaiChatCompletions,
        "non-custom non-Kimi presets keep preset protocol family"
    );
}

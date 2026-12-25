//! Storage tests for the 13 added catalog presets.

use tessari_chat_types::{CloudProviderDraft, ProtocolFamily};

use super::tests::{test_service, unwrap_ok};

const NEW_IDS: [&str; 13] = [
    "nvidia",
    "huggingface",
    "meta",
    "zai",
    "siliconflow",
    "volcengine-ark",
    "stepfun",
    "deepinfra",
    "requesty",
    "ollama-cloud",
    "aimlapi",
    "edenai",
    "vercel-gateway",
];

#[tokio::test]
async fn all_13_new_presets_save_masked_with_listing_and_fixed_family() {
    let svc = test_service().await;
    for id in NEW_IDS {
        let mut d = CloudProviderDraft::for_preset(id);
        d.api_key = "sk-test-catalog-0001".to_string();
        d.protocol_family = ProtocolFamily::AnthropicMessages;
        let v = unwrap_ok(svc.create(d).await);
        assert_eq!(
            v.protocol_family,
            ProtocolFamily::OpenaiChatCompletions,
            "{id} family"
        );
        assert!(v.supports_model_listing, "{id} listing enabled");
        assert!(v.has_api_key, "{id} has key");
        assert_eq!(v.api_key_mask.as_deref(), Some("****"), "{id} masked key");
    }
    let rows = unwrap_ok(svc.list().await);
    assert_eq!(rows.len(), 13, "13 new provider records stored");
}

#[tokio::test]
async fn zai_and_siliconflow_china_alt_urls_persist() {
    let svc = test_service().await;
    let mut z = CloudProviderDraft::for_preset("zai");
    z.api_key = "zai-key-123".to_string();
    z.base_url = "https://open.bigmodel.cn/api/paas/v4".to_string();
    let vz = unwrap_ok(svc.create(z).await);
    assert_eq!(vz.base_url, "https://open.bigmodel.cn/api/paas/v4");

    let mut sf = CloudProviderDraft::for_preset("siliconflow");
    sf.api_key = "sf-key-123".to_string();
    sf.base_url = "https://api.siliconflow.cn/v1".to_string();
    let vsf = unwrap_ok(svc.create(sf).await);
    assert_eq!(vsf.base_url, "https://api.siliconflow.cn/v1");
}

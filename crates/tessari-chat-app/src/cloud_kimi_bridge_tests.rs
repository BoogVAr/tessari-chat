//! App bridge tests for Kimi base URL normalization and protocol family routing.

use std::collections::BTreeMap;

use tessari_chat_storage::cloud_providers::CloudProviderRecord;
use tessari_chat_types::ProtocolFamily;

use crate::cloud_bridge::{fetch_input_from_form, fetch_input_from_record, form_to_draft};
use tessari_chat_ui::cloud_state::CloudProviderFormDraft;

#[test]
fn cloud_bridge_kimi_form_normalizes_coding_root_and_keeps_selected_family() {
    let mut form = CloudProviderFormDraft::for_preset("kimi-subscription");
    form.api_key = "test-key-0001".to_string();
    form.base_url = "https://api.kimi.ai/coding/".to_string();
    form.protocol_family = ProtocolFamily::AnthropicMessages;
    let draft = form_to_draft(&form, None).unwrap_or_else(|e| panic!("form_to_draft: {e}"));
    assert_eq!(draft.base_url, "https://api.kimi.ai/coding/v1");
    assert_eq!(draft.protocol_family, ProtocolFamily::AnthropicMessages);

    let input = fetch_input_from_form(&form, None, Vec::new())
        .unwrap_or_else(|e| panic!("fetch_input: {e}"));
    assert_eq!(input.base_url, "https://api.kimi.ai/coding/v1");
    assert_eq!(
        input.protocol_family,
        ProtocolFamily::AnthropicMessages,
        "fetch/test input uses selected protocol family for kimi-subscription"
    );
}

#[test]
fn cloud_bridge_kimi_record_fetch_input_respects_stored_family() {
    let rec = CloudProviderRecord {
        id: "rec-1".to_string(),
        preset_id: "kimi-subscription".to_string(),
        display_name: "Kimi (Subscription)".to_string(),
        base_url: "https://api.kimi.ai/coding/v1".to_string(),
        api_key: "test-key-0001".to_string(),
        enabled: true,
        protocol_family: ProtocolFamily::AnthropicMessages,
        supports_model_listing: true,
        models_cache: Vec::new(),
        models_fetched_at_ms: None,
        custom_headers: BTreeMap::new(),
        settings_extra: BTreeMap::new(),
        schema_version: 1,
        created_at_ms: 1,
        updated_at_ms: 1,
    };
    let input = fetch_input_from_record(&rec, Vec::new());
    assert_eq!(input.protocol_family, ProtocolFamily::AnthropicMessages);
    assert_eq!(input.base_url, "https://api.kimi.ai/coding/v1");
}

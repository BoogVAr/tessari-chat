//! Tests for `cloud_bridge` conversions and `StorageStore` CRUD bridge methods.

use std::sync::Arc;

use futures::stream::{self, BoxStream};
use tessari_chat_core::engines::{ChatRequest, Engine, EngineEvent};
use tessari_chat_storage::cloud_providers::{CloudProviderRecord, CloudProviderView};
use tessari_chat_storage::Storage;
use tessari_chat_types::{EngineId, ProtocolFamily, CLOUD_SECRET_MASK};
use tessari_chat_ui::cloud_state::{
    CloudProviderFormDraft, CloudProviderRowData, CLOUD_UI_SECRET_MASK,
};
use tessari_chat_ui::views::ChatStore;

use crate::cloud_bridge::{form_to_draft, rows_from_views};
use crate::store::{StorageServices, StorageStore};

struct NoopEngine;

impl Engine for NoopEngine {
    fn stream_chat(
        &self,
        _request: ChatRequest,
    ) -> BoxStream<'_, tessari_chat_core::Result<EngineEvent>> {
        Box::pin(stream::iter(vec![Ok(EngineEvent::Done)]))
    }
}

fn ok_or_panic<T, E: std::fmt::Display>(r: std::result::Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("expected Ok result, got error: {e}"),
    }
}

fn sample_record(key: &str) -> CloudProviderRecord {
    CloudProviderRecord {
        id: "row-1".to_string(),
        preset_id: "openrouter".to_string(),
        display_name: "OpenRouter".to_string(),
        base_url: "https://openrouter.ai/api/v1".to_string(),
        api_key: key.to_string(),
        enabled: true,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        models_cache: Vec::new(),
        models_fetched_at_ms: None,
        custom_headers: std::collections::BTreeMap::from([(
            "HTTP-Referer".to_string(),
            "https://old.example".to_string(),
        )]),
        settings_extra: std::collections::BTreeMap::new(),
        schema_version: 1,
        created_at_ms: 10,
        updated_at_ms: 20,
    }
}

fn sample_view(base_url: &str) -> CloudProviderView {
    CloudProviderView {
        id: "row-1".to_string(),
        preset_id: "openrouter".to_string(),
        display_name: "OpenRouter".to_string(),
        base_url: base_url.to_string(),
        enabled: true,
        protocol_family: ProtocolFamily::OpenaiChatCompletions,
        supports_model_listing: true,
        models_cache: Vec::new(),
        models_fetched_at_ms: None,
        custom_headers: std::collections::BTreeMap::from([(
            "HTTP-Referer".to_string(),
            CLOUD_SECRET_MASK.to_string(),
        )]),
        settings_extra: std::collections::BTreeMap::new(),
        has_api_key: true,
        api_key_mask: Some(CLOUD_SECRET_MASK.to_string()),
        schema_version: 1,
        created_at_ms: 10,
        updated_at_ms: 20,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cloud_bridge_form_blank_or_mask_keeps_stored_key_and_merges_masked_headers() {
    let existing = sample_record("real-stored-key-abc");
    let mut form = CloudProviderFormDraft {
        editing_id: Some("row-1".to_string()),
        api_key: String::new(),
        custom_headers_text: "HTTP-Referer: ****\nX-New: new-header-val\n".to_string(),
        ..CloudProviderFormDraft::for_preset("openrouter")
    };
    let d1 = ok_or_panic(form_to_draft(&form, Some(&existing)));
    assert_eq!(d1.api_key, "real-stored-key-abc");
    assert_eq!(
        d1.custom_headers.get("HTTP-Referer").map(String::as_str),
        Some("https://old.example")
    );
    assert_eq!(
        d1.custom_headers.get("X-New").map(String::as_str),
        Some("new-header-val")
    );

    form.api_key = CLOUD_UI_SECRET_MASK.to_string();
    let d2 = ok_or_panic(form_to_draft(&form, Some(&existing)));
    assert_eq!(d2.api_key, "real-stored-key-abc");

    form.api_key = "fresh-key-999".to_string();
    let d3 = ok_or_panic(form_to_draft(&form, Some(&existing)));
    assert_eq!(d3.api_key, "fresh-key-999");
    assert!(!format!("{d3:?}").contains("fresh-key-999"));

    // Brand-new header with mask literal is refused and error text never leaks secrets.
    let bad_form = CloudProviderFormDraft {
        custom_headers_text: "X-Brand-New: ****\n".to_string(),
        ..form
    };
    match form_to_draft(&bad_form, Some(&existing)) {
        Ok(d) => panic!("expected refusal for new header mask, got {}", d.preset_id),
        Err(msg) => {
            assert!(!msg.contains("real-stored-key-abc"));
            assert!(!msg.contains("fresh-key-999"));
        }
    }
}

#[test]
fn cloud_bridge_rows_mask_key_and_show_cleartext_warning_and_status() {
    let rows: Vec<CloudProviderRowData> = rows_from_views(
        vec![
            sample_view("https://openrouter.ai/api/v1"),
            sample_view("http://192.0.2.10:8080/v1"),
            sample_view("http://127.0.0.1:8080/v1"),
        ],
        None,
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].api_key_mask.as_deref(), Some("****"));
    assert!(rows[0].has_api_key);
    assert!(!rows[0].status_text.is_empty());
    assert!(rows[0].cleartext_warning.is_none());
    let http_warn = rows[1].cleartext_warning.as_deref().unwrap_or_default();
    assert!(
        http_warn.contains("http://"),
        "cleartext warning present: {http_warn:?}"
    );
    assert!(http_warn.contains("API key"));
    assert!(
        rows[2].cleartext_warning.is_none(),
        "loopback http needs no cleartext warning"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cloud_bridge_store_crud_via_chat_store_returns_masked_rows_only() {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("in-memory storage failed: {e}"));
    let services = StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let root =
        std::env::temp_dir().join(format!("tessari-cloud-store-bridge-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let store = StorageStore::new(
        services,
        root.join("engines"),
        Vec::new(),
        Arc::new(NoopEngine),
        EngineId::new("fake"),
        "fake".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    );

    let mut form = CloudProviderFormDraft::for_preset("openrouter");
    form.api_key = "test-key-0001".to_string();
    form.custom_headers_text = "HTTP-Referer: https://app.example".to_string();
    let rows = ok_or_panic(<StorageStore as ChatStore>::cloud_save(&store, form).await);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].api_key_mask.as_deref(), Some("****"));
    assert!(rows[0].has_api_key);
    assert!(!format!("{rows:?}").contains("test-key-0001"));

    let listed = ok_or_panic(<StorageStore as ChatStore>::cloud_list(&store).await);
    assert_eq!(listed, rows);

    // Update with blank key keeps stored secret in DB and never renders raw key.
    let mut edit = CloudProviderFormDraft::for_preset("openrouter");
    edit.editing_id = Some(rows[0].id.clone());
    edit.display_name = "OpenRouter Updated".to_string();
    edit.api_key = String::new();
    let edited = ok_or_panic(<StorageStore as ChatStore>::cloud_save(&store, edit).await);
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].display_name, "OpenRouter Updated");
    assert!(!format!("{edited:?}").contains("test-key-0001"));

    let after =
        ok_or_panic(<StorageStore as ChatStore>::cloud_delete(&store, rows[0].id.clone()).await);
    assert!(after.is_empty());
    assert!(ok_or_panic(<StorageStore as ChatStore>::cloud_list(&store).await).is_empty());
}

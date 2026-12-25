//! StorageStore cloud_connect input and own-server guards.

use tessari_chat_ui::views::ChatStore;

use crate::mcp_manager_http_fixture::LoopbackHttp;

use super::cloud_engine_test_support::{
    err_of, make_store, ok_or_panic, sse_chunk, sse_reply_raw, KEY,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cloud_connect_validates_inputs_and_refuses_own_server_port() {
    let srv = LoopbackHttp::start(|_| {
        sse_reply_raw(format!(
            "{}data: [DONE]\n\n",
            sse_chunk("OK_LOCAL_PORT", Some("stop"))
        ))
    });
    let (store, storage, _tmp) = make_store().await;

    let unknown_err = err_of(
        store
            .cloud_connect("no-such-id".to_string(), "m1".to_string())
            .await,
        "unknown id",
    );
    assert!(
        unknown_err.contains("not found") || unknown_err.contains("no longer"),
        "unknown id error explicit: {unknown_err}"
    );

    let rows = ok_or_panic(
        store
            .cloud_save({
                let mut f =
                    tessari_chat_ui::cloud_state::CloudProviderFormDraft::for_preset("moonshot");
                f.base_url = srv.url("/v1");
                f.api_key = KEY.to_string();
                f
            })
            .await,
    )
    .await;
    let id = rows[0].id.clone();
    let blank_err = err_of(
        store.cloud_connect(id.clone(), "   ".to_string()).await,
        "blank model",
    );
    assert!(
        blank_err.contains("model") && blank_err.to_lowercase().contains("required"),
        "blank model explicit error: {blank_err}"
    );

    let own_srv = LoopbackHttp::start(|_| {
        sse_reply_raw(format!(
            "{}data: [DONE]\n\n",
            sse_chunk("SHOULD_NOT_RUN", Some("stop"))
        ))
    });
    let own_port = own_srv.addr.port();
    storage
        .settings()
        .set::<tessari_chat_infrastructure::server::ServerSettings>(
            "server_settings",
            &tessari_chat_infrastructure::server::ServerSettings {
                port: own_port,
                ..Default::default()
            },
        )
        .await
        .unwrap_or_else(|e| panic!("set server_settings: {e}"));
    let own_rows = ok_or_panic(
        store
            .cloud_save({
                let mut f =
                    tessari_chat_ui::cloud_state::CloudProviderFormDraft::for_preset("moonshot");
                f.base_url = own_srv.url("/v1");
                f.api_key = KEY.to_string();
                f
            })
            .await,
    )
    .await;
    let own_id = own_rows
        .iter()
        .find(|r| r.base_url.contains(&own_port.to_string()))
        .map(|r| r.id.clone())
        .unwrap_or_else(|| panic!("own row found: {own_rows:?}"));
    let own_err = err_of(
        store.cloud_connect(own_id, "m1".to_string()).await,
        "own server",
    );
    assert!(
        own_err.contains("Server") || own_err.contains("validation"),
        "own-server refusal: {own_err}"
    );
    assert_eq!(
        own_srv.count_path("/v1/chat/completions"),
        0,
        "no HTTP POST sent to own server port"
    );

    let good_label = ok_or_panic(store.cloud_connect(id, "m1".to_string()).await).await;
    assert!(
        good_label.ends_with(" / m1"),
        "valid connect returns label: {good_label}"
    );
}

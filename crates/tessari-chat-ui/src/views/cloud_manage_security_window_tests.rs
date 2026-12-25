//! Headless GPUI window tests for cloud key handling and cleartext warnings.

use std::sync::Arc;

use gpui::TestAppContext;

use crate::views::test_store::FakeStore;

use super::cloud_manage_window_tests::{
    click_sel, draw_now, mount_manage_launch, sample_row, set_input,
};

#[gpui::test]
fn cloud_manage_password_input_labels_and_stored_mask_indicator(cx: &mut TestAppContext) {
    let store = Arc::new(FakeStore::default());
    store
        .cloud
        .seed_row(sample_row("r1"), "test-key-0001-rawsecret");
    let (view, vtc) = mount_manage_launch(cx, store);
    click_sel(vtc, "cloud-edit-r1");
    assert!(view.read_with(vtc, |v, _| v.cloud_ui.form_open));
    assert!(vtc.debug_bounds("cloud-api-key-input").is_some());
    assert!(vtc.debug_bounds("cloud-base-url-input").is_some());
    assert_eq!(
        view.read_with(vtc, |v, cx| v
            .cloud_inputs
            .api_key
            .read(cx)
            .value()
            .to_string()),
        "",
        "secret input never prefilled with raw key"
    );
    let key_aria = view.read_with(vtc, |v, _| format!("{:?}", v.cloud_ui.form));
    assert!(!key_aria.contains("test-key-0001-rawsecret"));
    let api_entity = view.read_with(vtc, |v, _| v.cloud_inputs.api_key.clone());
    set_input(
        vtc,
        &api_entity,
        crate::launch_cloud_state::CloudField::ApiKey,
        "test-key-0001-typed-rawsecret",
        &view,
    );
    view.read_with(vtc, |v, _| {
        let typed = "test-key-0001-typed-rawsecret";
        if let Some(s) = &v.cloud_ui.status_line {
            assert!(!s.contains(typed), "raw key never leaks into status_line");
        }
        if let Some(e) = &v.cloud_ui.form_error {
            assert!(!e.contains(typed), "raw key never leaks into form_error");
        }
        let dbg_form = format!("{:?}", v.cloud_ui.form);
        assert!(
            !dbg_form.contains(typed),
            "raw key never leaks into Debug of form"
        );
        assert!(!dbg_form.contains("test-key-0001-rawsecret"));
    });
}

#[gpui::test]
fn cloud_manage_create_blank_required_key_refuses_with_zero_store_writes(cx: &mut TestAppContext) {
    let store = Arc::new(FakeStore::default());
    let check = Arc::clone(&store);
    let (view, vtc) = mount_manage_launch(cx, store);
    click_sel(vtc, "cloud-preset-openrouter");
    assert!(view.read_with(vtc, |v, _| v.cloud_ui.form_open));
    click_sel(vtc, "cloud-form-save");
    assert_eq!(
        check
            .cloud
            .saved_forms
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .len(),
        0,
        "0 FakeStore writes on blank create key"
    );
    assert!(view.read_with(vtc, |v, _| v.cloud_ui.api_key_error.is_some()));
    assert!(
        view.read_with(vtc, |v, _| v.cloud_ui.form_open),
        "form stays open preserving input"
    );
}

#[gpui::test]
fn cloud_manage_save_fake_key_and_edit_blank_keeps_stored_secret(cx: &mut TestAppContext) {
    let store = Arc::new(FakeStore::default());
    let check = Arc::clone(&store);
    let (_view, vtc) = mount_manage_launch(cx, store);
    click_sel(vtc, "cloud-preset-openrouter");
    let key_entity = _view.read_with(vtc, |v, _| v.cloud_inputs.api_key.clone());
    set_input(
        vtc,
        &key_entity,
        crate::launch_cloud_state::CloudField::ApiKey,
        "sk-or-test-123456",
        &_view,
    );
    click_sel(vtc, "cloud-form-save");
    let saved_forms = check
        .cloud
        .saved_forms
        .lock()
        .unwrap_or_else(|e| panic!("{e}"))
        .clone();
    assert_eq!(saved_forms.len(), 1);
    assert_eq!(saved_forms[0].api_key, "sk-or-test-123456");
    assert_eq!(
        check
            .cloud
            .secrets
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .len(),
        1
    );
    let row_id = saved_forms[0].editing_id.clone();
    let saved_row_id = check.cloud.rows.lock().unwrap_or_else(|e| panic!("{e}"))[0]
        .id
        .clone();
    let _ = row_id;
    assert_eq!(
        check.cloud.raw_secret_of(&saved_row_id).as_deref(),
        Some("sk-or-test-123456")
    );

    click_sel(
        vtc,
        Box::leak(format!("cloud-edit-{saved_row_id}").into_boxed_str()),
    );
    assert_eq!(
        _view.read_with(vtc, |v, cx| v
            .cloud_inputs
            .api_key
            .read(cx)
            .value()
            .to_string()),
        "",
        "edit opens with blank secret field and **** indicator instead"
    );
    click_sel(vtc, "cloud-form-save");
    assert_eq!(
        check.cloud.raw_secret_of(&saved_row_id).as_deref(),
        Some("sk-or-test-123456"),
        "blank edit save must not overwrite stored key with mask or empty string"
    );
}

#[gpui::test]
fn cloud_manage_cleartext_http_warning_shown_nonblocking_and_loopback_absent(
    cx: &mut TestAppContext,
) {
    let store = Arc::new(FakeStore::default());
    let check = Arc::clone(&store);
    let (view, vtc) = mount_manage_launch(cx, store);
    click_sel(vtc, "cloud-preset-custom");
    let url_entity = view.read_with(vtc, |v, _| v.cloud_inputs.base_url.clone());
    let key_entity = view.read_with(vtc, |v, _| v.cloud_inputs.api_key.clone());
    set_input(
        vtc,
        &url_entity,
        crate::launch_cloud_state::CloudField::BaseUrl,
        "http://example.com/v1",
        &view,
    );
    set_input(
        vtc,
        &key_entity,
        crate::launch_cloud_state::CloudField::ApiKey,
        "test-key-0001",
        &view,
    );
    draw_now(vtc);
    assert!(
        vtc.debug_bounds("cloud-cleartext-warning").is_some(),
        "cleartext warning visible for non-loopback http"
    );
    click_sel(vtc, "cloud-form-save");
    assert_eq!(
        check
            .cloud
            .saved_forms
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .len(),
        1,
        "cleartext warning is non-blocking for Save"
    );

    click_sel(vtc, "cloud-preset-custom");
    set_input(
        vtc,
        &url_entity,
        crate::launch_cloud_state::CloudField::BaseUrl,
        "http://127.0.0.1:8080/v1",
        &view,
    );
    draw_now(vtc);
    assert!(
        vtc.debug_bounds("cloud-cleartext-warning").is_none(),
        "loopback http has no cleartext warning"
    );
}

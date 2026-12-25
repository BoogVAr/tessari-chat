//! Input entities, text sync and focus application for cloud views.

use gpui::{AppContext, Context, Entity, FocusHandle, Focusable, Window};
use gpui_component::input::{InputEvent, InputState};

use super::RootView;
use crate::launch_cloud_reducer::{reduce_cloud, CloudUiMsg};
use crate::launch_cloud_state::{CloudField, FocusTarget};

pub(crate) struct CloudInputs {
    pub(crate) display_name: Entity<InputState>,
    pub(crate) api_key: Entity<InputState>,
    pub(crate) base_url: Entity<InputState>,
    pub(crate) custom_headers: Entity<InputState>,
    pub(crate) model_id: Entity<InputState>,
    pub(crate) model_filter: Entity<InputState>,
    pub(crate) focus_manage: FocusHandle,
    pub(crate) focus_back: FocusHandle,
    pub(crate) focus_add: FocusHandle,
    pub(crate) sync_pending: bool,
}

fn make_input(
    window: &mut Window,
    cx: &mut Context<RootView>,
    placeholder: &str,
    field: CloudField,
) -> Entity<InputState> {
    let e = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_string()));
    cx.subscribe(&e, move |this, ent, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            this.cloud_inputs.sync_pending = false;
            let v = ent.read(cx).value().to_string();
            reduce_cloud(&mut this.cloud_ui, CloudUiMsg::FieldEdited(field, v));
            cx.notify();
        }
    })
    .detach();
    e
}

impl CloudInputs {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<RootView>) -> Self {
        Self {
            display_name: make_input(window, cx, "Display name", CloudField::DisplayName),
            api_key: make_input(window, cx, "", CloudField::ApiKey),
            base_url: make_input(
                window,
                cx,
                "https://api.example.com/v1",
                CloudField::BaseUrl,
            ),
            custom_headers: make_input(
                window,
                cx,
                "X-Custom-Header: value",
                CloudField::CustomHeaders,
            ),
            model_id: make_input(window, cx, "k3.2-flash", CloudField::ModelId),
            model_filter: make_input(
                window,
                cx,
                "Type model id to filter",
                CloudField::ModelFilter,
            ),
            focus_manage: cx.focus_handle(),
            focus_back: cx.focus_handle(),
            focus_add: cx.focus_handle(),
            sync_pending: false,
        }
    }
}

fn sync_one(
    entity: &Entity<InputState>,
    want: &str,
    window: &mut Window,
    cx: &mut Context<RootView>,
) {
    if entity.read(cx).value().as_ref() != want {
        entity.update(cx, |i, cx| i.set_value(want.to_string(), window, cx));
    }
}

/// Syncs `InputState` text from reducer state (without re-triggering Change loops).
pub(crate) fn sync_cloud_inputs(
    this: &mut RootView,
    window: &mut Window,
    cx: &mut Context<RootView>,
) {
    if !this.cloud_inputs.sync_pending {
        return;
    }
    this.cloud_inputs.sync_pending = false;
    sync_one(
        &this.cloud_inputs.display_name,
        &this.cloud_ui.form.display_name,
        window,
        cx,
    );
    sync_one(
        &this.cloud_inputs.api_key,
        &this.cloud_ui.form.api_key,
        window,
        cx,
    );
    sync_one(
        &this.cloud_inputs.base_url,
        &this.cloud_ui.form.base_url,
        window,
        cx,
    );
    sync_one(
        &this.cloud_inputs.custom_headers,
        &this.cloud_ui.form.custom_headers_text,
        window,
        cx,
    );
    sync_one(
        &this.cloud_inputs.model_id,
        &this.cloud_ui.model_id,
        window,
        cx,
    );
    sync_one(
        &this.cloud_inputs.model_filter,
        &this.cloud_ui.model_filter,
        window,
        cx,
    );
}

/// Applies one pending deterministic `focus_request` from the reducer to a real GPUI handle.
pub(crate) fn apply_cloud_focus(
    this: &mut RootView,
    window: &mut Window,
    cx: &mut Context<RootView>,
) {
    if let Some(target) = this.cloud_ui.focus_request.take() {
        let handle = match target {
            FocusTarget::ManageButton => this.cloud_inputs.focus_manage.clone(),
            FocusTarget::BackButton => this.cloud_inputs.focus_back.clone(),
            FocusTarget::AddButton => this.cloud_inputs.focus_add.clone(),
            FocusTarget::ApiKey => this.cloud_inputs.api_key.read(cx).focus_handle(cx),
            FocusTarget::BaseUrl => this.cloud_inputs.base_url.read(cx).focus_handle(cx),
        };
        handle.focus(window, cx);
    }
}

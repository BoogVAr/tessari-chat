//! Nonblocking `RootView` handlers bridging cloud UI state to `ChatStore`.

use gpui::Context;
use tessari_chat_types::{normalize_kimi_coding_base_url, ProtocolFamily};

use super::cloud_providers_inputs::apply_cloud_focus;
use super::RootView;
use crate::app::Message;
use crate::cloud_state::{CloudProviderFormDraft, CloudProviderRowData};
use crate::launch_cloud_reducer::{reduce_cloud, validate_form_for_save, CloudUiMsg};
use crate::launch_cloud_state::{CloudField, FocusTarget, LaunchTab};

impl RootView {
    fn next_cloud_seq(&self) -> u64 {
        self.cloud_ui.op_seq.wrapping_add(1)
    }

    fn cloud_form_snapshot_from_inputs(&self, cx: &gpui::App) -> CloudProviderFormDraft {
        let mut f = self.cloud_ui.form.clone();
        f.display_name = self.cloud_inputs.display_name.read(cx).value().to_string();
        f.api_key = self.cloud_inputs.api_key.read(cx).value().to_string();
        f.base_url = normalize_kimi_coding_base_url(&self.cloud_inputs.base_url.read(cx).value());
        f.custom_headers_text = self
            .cloud_inputs
            .custom_headers
            .read(cx)
            .value()
            .to_string();
        f
    }

    fn cloud_row_test_draft(row: &CloudProviderRowData) -> CloudProviderFormDraft {
        CloudProviderFormDraft {
            editing_id: Some(row.id.clone()),
            preset_id: row.preset_id.clone(),
            display_name: row.display_name.clone(),
            base_url: row.base_url.clone(),
            api_key: String::new(),
            enabled: row.enabled,
            protocol_family: row.protocol_family,
            supports_model_listing: row.supports_model_listing,
            custom_headers_text: row
                .custom_headers
                .keys()
                .map(|k| format!("{k}: ****"))
                .collect::<Vec<_>>()
                .join("\n"),
            settings_extra_text: row
                .settings_extra
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    pub(super) fn cloud_select_tab(&mut self, tab: LaunchTab, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::SelectTab(tab));
        if tab == LaunchTab::CloudProvider && !self.cloud_ui.rows_loaded {
            self.cloud_refresh_rows(cx);
        }
        cx.notify();
    }

    pub(super) fn cloud_open_manage(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::OpenManage);
        apply_cloud_focus(self, window, cx);
        self.cloud_refresh_rows(cx);
        cx.notify();
    }

    pub(super) fn cloud_close_manage(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::CloseManage);
        apply_cloud_focus(self, window, cx);
        cx.notify();
    }

    pub(super) fn cloud_open_add_form(
        &mut self,
        preset_id: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::OpenAddForm(preset_id));
        self.cloud_inputs.sync_pending = true;
        apply_cloud_focus(self, window, cx);
        cx.notify();
    }

    pub(super) fn cloud_open_add_for_launch(
        &mut self,
        preset_id: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::OpenManage);
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::OpenAddForm(preset_id));
        self.cloud_inputs.sync_pending = true;
        self.cloud_ui.focus_request = Some(FocusTarget::ApiKey);
        apply_cloud_focus(self, window, cx);
        self.cloud_refresh_rows(cx);
        cx.notify();
    }

    pub(super) fn cloud_open_edit_form(
        &mut self,
        row_id: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::OpenEditForm(row_id));
        self.cloud_inputs.sync_pending = true;
        apply_cloud_focus(self, window, cx);
        cx.notify();
    }

    pub(super) fn cloud_close_form(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::CloseForm);
        self.cloud_inputs.sync_pending = true;
        apply_cloud_focus(self, window, cx);
        cx.notify();
    }

    pub(super) fn cloud_select_region(&mut self, base_url: String, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::SelectRegion { base_url });
        self.cloud_inputs.sync_pending = true;
        cx.notify();
    }

    pub(super) fn cloud_select_protocol(&mut self, family: ProtocolFamily, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::SelectProtocolFamily(family));
        cx.notify();
    }

    pub(super) fn cloud_select_row(&mut self, id: String, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::SelectRow(id));
        self.cloud_inputs.sync_pending = true;
        cx.notify();
    }

    pub(super) fn cloud_picker_model(&mut self, model_id: String, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::PickerModelChosen(model_id));
        self.cloud_inputs.sync_pending = true;
        cx.notify();
    }

    pub(super) fn cloud_clear_filter(&mut self, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::ClearModelFilter);
        self.cloud_inputs.sync_pending = true;
        cx.notify();
    }

    pub(super) fn cloud_ask_delete(&mut self, id: String, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::AskDelete(id));
        cx.notify();
    }

    pub(super) fn cloud_cancel_delete(&mut self, cx: &mut Context<Self>) {
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::CancelDelete);
        cx.notify();
    }

    pub(super) fn cloud_refresh_rows(&mut self, cx: &mut Context<Self>) {
        let seq = self.next_cloud_seq();
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::RowsLoading { seq });
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.cloud_list().await;
            let _ = this.update(&mut *cx, |this, cx| {
                reduce_cloud(&mut this.cloud_ui, CloudUiMsg::RowsLoaded { seq, result });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cloud_start_save(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let form = self.cloud_form_snapshot_from_inputs(cx);
        reduce_cloud(
            &mut self.cloud_ui,
            CloudUiMsg::FieldEdited(CloudField::BaseUrl, form.base_url.clone()),
        );
        reduce_cloud(
            &mut self.cloud_ui,
            CloudUiMsg::FormDraftUpdated(form.clone()),
        );
        if let Err((field, msg)) = validate_form_for_save(&self.cloud_ui) {
            reduce_cloud(&mut self.cloud_ui, CloudUiMsg::LocalSaveInvalid(field, msg));
            apply_cloud_focus(self, window, cx);
            cx.notify();
            return;
        }
        let seq = self.next_cloud_seq();
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::SaveStarted { seq });
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.cloud_save(form.clone()).await;
            let follow = result.as_ref().ok().and_then(|rows| {
                if let Some(eid) = &form.editing_id {
                    return Some(eid.clone());
                }
                let want_base = normalize_kimi_coding_base_url(&form.base_url);
                rows.iter()
                    .find(|r| r.preset_id == form.preset_id && r.base_url == want_base)
                    .map(|r| r.id.clone())
            });
            let mapped = result.map(|rows| (rows, follow.clone()));
            let _ = this.update(&mut *cx, |this, cx| {
                reduce_cloud(
                    &mut this.cloud_ui,
                    CloudUiMsg::SaveFinished {
                        seq,
                        result: mapped,
                    },
                );
                if seq == this.cloud_ui.op_seq {
                    if let Some(fid) = follow {
                        this.cloud_start_fetch(fid, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cloud_start_test(&mut self, target: String, cx: &mut Context<Self>) {
        let form = if target == "form" {
            self.cloud_form_snapshot_from_inputs(cx)
        } else {
            match self.cloud_ui.rows.iter().find(|r| r.id == target) {
                Some(r) => Self::cloud_row_test_draft(r),
                None => return,
            }
        };
        let seq = self.next_cloud_seq();
        reduce_cloud(
            &mut self.cloud_ui,
            CloudUiMsg::TestStarted {
                seq,
                target: target.clone(),
            },
        );
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.cloud_test_connection(form).await;
            let _ = this.update(&mut *cx, |this, cx| {
                reduce_cloud(
                    &mut this.cloud_ui,
                    CloudUiMsg::TestFinished {
                        seq,
                        target,
                        result,
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cloud_start_fetch(&mut self, row_id: String, cx: &mut Context<Self>) {
        let seq = self.next_cloud_seq();
        reduce_cloud(
            &mut self.cloud_ui,
            CloudUiMsg::FetchStarted {
                seq,
                row_id: row_id.clone(),
            },
        );
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.cloud_fetch_models(row_id.clone()).await;
            let _ = this.update(&mut *cx, |this, cx| {
                reduce_cloud(
                    &mut this.cloud_ui,
                    CloudUiMsg::FetchFinished {
                        seq,
                        row_id,
                        result,
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cloud_start_connect(&mut self, cx: &mut Context<Self>) {
        let row_id = match self.cloud_ui.selected_row_id.clone() {
            Some(id) => id,
            None => return,
        };
        let model_id = self
            .cloud_inputs
            .model_id
            .read(cx)
            .value()
            .trim()
            .to_string();
        if model_id.is_empty() {
            return;
        }
        reduce_cloud(
            &mut self.cloud_ui,
            CloudUiMsg::FieldEdited(CloudField::ModelId, model_id.clone()),
        );
        let seq = self.next_cloud_seq();
        reduce_cloud(&mut self.cloud_ui, CloudUiMsg::ConnectStarted { seq });
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.cloud_connect(row_id, model_id).await;
            let _ = this.update(&mut *cx, |this, cx| {
                if let Ok(label) = &result {
                    this.dispatch(Message::EngineLabel(label.clone()), cx);
                }
                reduce_cloud(
                    &mut this.cloud_ui,
                    CloudUiMsg::ConnectFinished { seq, result },
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cloud_confirm_delete(&mut self, id: String, cx: &mut Context<Self>) {
        let seq = self.next_cloud_seq();
        reduce_cloud(
            &mut self.cloud_ui,
            CloudUiMsg::DeleteStarted {
                seq,
                row_id: id.clone(),
            },
        );
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let res = store.cloud_delete(id.clone()).await;
            let _ = this.update(&mut *cx, |this, cx| {
                let mapped = match &res {
                    Ok(rows) => {
                        let name = this
                            .cloud_ui
                            .rows
                            .iter()
                            .find(|r| r.id == id)
                            .map(|r| r.display_name.clone())
                            .unwrap_or_else(|| "provider".to_string());
                        Ok((rows.clone(), name))
                    }
                    Err(e) => Err(e.clone()),
                };
                reduce_cloud(
                    &mut this.cloud_ui,
                    CloudUiMsg::DeleteFinished {
                        seq,
                        row_id: id,
                        result: mapped,
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }
}

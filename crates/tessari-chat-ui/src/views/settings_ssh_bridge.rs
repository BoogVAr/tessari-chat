//! Store effect runner and `RootView` SSH bridge actions (`SH4`).

use gpui::Context;

use crate::app::Message;
use crate::ssh_state::{reduce_ssh_ui, AddHostMode, SshManualForm, SshUiEffect, SshUiMsg};

use super::RootView;

impl RootView {
    /// Reloads SSH hosts from the registry store off the UI thread.
    pub(crate) fn ssh_refresh_hosts(&mut self, cx: &mut Context<Self>) {
        self.ssh_ui.hosts_loading = true;
        self.run_ssh_effects(vec![SshUiEffect::LoadHosts], cx);
        cx.notify();
    }

    /// Opens `Add host` flow on the default `FromConfig` tab and loads preview.
    pub(crate) fn ssh_open_add_host(&mut self, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::OpenAddHost);
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Returns from `Add host` to the `SSH hosts` list.
    pub(crate) fn ssh_close_add_host(&mut self, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::CloseAddHost);
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Switches the segmented `Add host` tab.
    pub(crate) fn ssh_select_add_mode(&mut self, mode: AddHostMode, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::SelectAddMode(mode));
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Re-reads `~/.ssh/config` read-only on explicit refresh click.
    pub(crate) fn ssh_refresh_candidates(&mut self, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::RefreshConfig);
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Requests importing one config alias through the pure reducer.
    pub(crate) fn ssh_import_candidate(&mut self, alias: String, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::ImportRequested(alias));
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Validates manual inputs through the reducer and saves valid drafts.
    pub(crate) fn ssh_manual_save(&mut self, cx: &mut Context<Self>) {
        self.ssh_ui.manual = SshManualForm {
            name: self.ssh_inputs.name.read(cx).value().to_string(),
            hostname: self.ssh_inputs.hostname.read(cx).value().to_string(),
            port: self.ssh_inputs.port.read(cx).value().to_string(),
            username: self.ssh_inputs.username.read(cx).value().to_string(),
            identity_file: self.ssh_inputs.identity.read(cx).value().to_string(),
        };
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::ManualSaveRequested);
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Shows confirmation for deleting one registry row.
    pub(crate) fn ssh_request_delete(&mut self, id: String, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::DeleteRequested(id));
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Cancels pending delete confirmation without store writes.
    pub(crate) fn ssh_cancel_delete(&mut self, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::CancelDelete);
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Executes confirmed DB-only registry row deletion.
    pub(crate) fn ssh_confirm_delete(&mut self, cx: &mut Context<Self>) {
        let effects = reduce_ssh_ui(&mut self.ssh_ui, SshUiMsg::ConfirmDelete);
        self.run_ssh_effects(effects, cx);
        cx.notify();
    }

    /// Runs non-interactive connection probe and records non-color status text.
    pub(crate) fn ssh_test_host(&mut self, id: String, cx: &mut Context<Self>) {
        self.run_ssh_effects(vec![SshUiEffect::TestConnection(id)], cx);
        cx.notify();
    }

    /// Executes SSH UI store effects off the UI thread (`cx.spawn`).
    pub(crate) fn run_ssh_effects(&mut self, effects: Vec<SshUiEffect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                SshUiEffect::LoadHosts => {
                    let store = self.store.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.list_ssh_hosts().await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            match res {
                                Ok(hosts) => {
                                    reduce_ssh_ui(&mut this.ssh_ui, SshUiMsg::HostsLoaded(hosts));
                                }
                                Err(error) => {
                                    this.ssh_ui.hosts_loading = false;
                                    this.ssh_ui.general_error = Some(error);
                                }
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
                SshUiEffect::LoadCandidates => {
                    let store = self.store.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.preview_ssh_config_hosts().await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            let msg = match res {
                                Ok(cands) => SshUiMsg::CandidatesLoaded(cands),
                                Err(error) => SshUiMsg::CandidatesFailed(error),
                            };
                            reduce_ssh_ui(&mut this.ssh_ui, msg);
                            cx.notify();
                        });
                    })
                    .detach();
                }
                SshUiEffect::ImportCandidate(cand) => {
                    let store = self.store.clone();
                    let alias = cand.alias.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.import_ssh_config_candidate(cand).await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            let msg = match res {
                                Ok(h) => SshUiMsg::ImportSucceeded(h),
                                Err(error) => SshUiMsg::ImportFailed { alias, error },
                            };
                            reduce_ssh_ui(&mut this.ssh_ui, msg);
                            cx.notify();
                        });
                    })
                    .detach();
                }
                SshUiEffect::AddManualHost(draft) => {
                    let store = self.store.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.add_ssh_host_manual(draft).await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            match res {
                                Ok(h) => {
                                    reduce_ssh_ui(
                                        &mut this.ssh_ui,
                                        SshUiMsg::ManualSaveSucceeded(h),
                                    );
                                    this.ssh_inputs.sync_manual = true;
                                }
                                Err(error) => {
                                    reduce_ssh_ui(
                                        &mut this.ssh_ui,
                                        SshUiMsg::ManualSaveFailed(error),
                                    );
                                }
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
                SshUiEffect::DeleteHost(id) => {
                    let store = self.store.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.delete_ssh_host(id.clone()).await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            match res {
                                Ok(()) => {
                                    reduce_ssh_ui(&mut this.ssh_ui, SshUiMsg::DeleteSucceeded(id));
                                }
                                Err(error) => this.ssh_ui.general_error = Some(error),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
                SshUiEffect::TestConnection(id) => {
                    let store = self.store.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.test_ssh_host_connection(id.clone()).await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            let msg = match res {
                                Ok(()) => SshUiMsg::ProbeSucceeded(id),
                                Err(error) => SshUiMsg::ProbeFailed { id, error },
                            };
                            reduce_ssh_ui(&mut this.ssh_ui, msg);
                            cx.notify();
                        });
                    })
                    .detach();
                }
                SshUiEffect::ListRemoteDir {
                    host_id,
                    remote_dir,
                } => {
                    let store = self.store.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.list_remote_folder_entries(host_id, remote_dir).await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            let msg = match res {
                                Ok(entries) => SshUiMsg::PickerBrowseLoaded(entries),
                                Err(error) => SshUiMsg::PickerBrowseFailed(error),
                            };
                            reduce_ssh_ui(&mut this.ssh_ui, msg);
                            cx.notify();
                        });
                    })
                    .detach();
                }
                SshUiEffect::SetChatRemote(target) => {
                    let Some(chat_id) = self.state.current else {
                        continue;
                    };
                    let store = self.store.clone();
                    cx.spawn(async move |this, cx| {
                        let res = store.set_chat_remote_target(chat_id, target).await;
                        let _ = this.update(&mut *cx, |this, cx| {
                            match res {
                                Ok(updated) => {
                                    this.ssh_ui.picker_open = false;
                                    this.dispatch(Message::ChatUpserted(updated), cx);
                                }
                                Err(error) => {
                                    this.ssh_ui.picker_error = Some(error);
                                    this.ssh_ui.picker_open = true;
                                }
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
        }
    }
}

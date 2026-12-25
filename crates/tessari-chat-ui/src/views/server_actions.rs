//! Server actions on RootView: snapshot refresh, poll, start/stop, save, clear and input sync.

use std::time::Duration;

use gpui::{Context, Entity, Window};
use gpui_component::input::InputState;

use crate::app::Message;

use super::RootView;

fn sync_field(
    entity: &Entity<InputState>,
    want: String,
    last: &mut String,
    window: &mut Window,
    cx: &mut Context<RootView>,
) {
    if *last != want && entity.read(cx).value().as_ref() != want {
        entity.update(cx, |i, cx| i.set_value(want.clone(), window, cx));
    }
    *last = want;
}

pub(super) fn sync_server_inputs(
    this: &mut RootView,
    window: &mut Window,
    cx: &mut Context<RootView>,
) {
    let s = &this.state.server;
    let wants = [
        s.draft_port.clone(),
        s.draft_prefix.clone(),
        s.draft_key.clone(),
        s.draft_cors.clone(),
    ];
    let inputs = [
        this.server_port_input.clone(),
        this.server_prefix_input.clone(),
        this.server_key_input.clone(),
        this.server_cors_input.clone(),
    ];
    for ((input, want), last) in inputs
        .iter()
        .zip(wants)
        .zip(this.server_last_synced.iter_mut())
    {
        sync_field(input, want, last, window, cx);
    }
    sync_field(
        &this.server_search_input,
        s.query.clone(),
        &mut this.server_search_synced,
        window,
        cx,
    );
    sync_field(
        &this.server_tool_search_input,
        s.tool_query.clone(),
        &mut this.server_tool_search_synced,
        window,
        cx,
    );
}

impl RootView {
    pub(crate) fn enter_server_page(&mut self, cx: &mut Context<Self>) {
        self.refresh_server_snapshot(cx);
        self.refresh_server_integrations(cx);
        if self.server_polling_started {
            return;
        }
        self.server_polling_started = true;
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| loop {
            bg.timer(Duration::from_millis(1500)).await;
            let still_on_server = this
                .read_with(cx, |v, _| v.state.nav == crate::app::NavSection::Server)
                .unwrap_or(false);
            if !still_on_server {
                let _ = this.update(&mut *cx, |v, _| {
                    v.server_polling_started = false;
                });
                break;
            }
            let _ = this.update(&mut *cx, |v, cx| {
                v.refresh_server_snapshot(cx);
            });
        })
        .detach();
    }

    pub(crate) fn next_server_seq(&mut self) -> u64 {
        self.server_seq_counter = self.server_seq_counter.saturating_add(1);
        self.server_seq_counter
    }

    pub(crate) fn refresh_server_integrations(&mut self, cx: &mut Context<Self>) {
        if self.server_tools_loading {
            return;
        }
        self.server_tools_loading = true;
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.server_integrations().await;
            let _ = this.update(&mut *cx, |v, cx| {
                v.server_tools_loading = false;
                if let Ok(list) = result {
                    v.dispatch(Message::ServerIntegrationsLoaded(list), cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn refresh_server_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.server_refreshing {
            return;
        }
        self.server_refreshing = true;
        let seq = self.next_server_seq();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.server_snapshot().await;
            let _ = this.update(&mut *cx, |v, cx| {
                v.server_refreshing = false;
                match result {
                    Ok(snap) => v.dispatch(
                        Message::ServerSnapshotLoaded {
                            seq,
                            snapshot: Box::new(snap),
                        },
                        cx,
                    ),
                    Err(err) => v.dispatch(Message::ServerActionError(Some(err)), cx),
                }
            });
        })
        .detach();
    }
}

pub(super) fn refresh_server_now(this: &mut RootView, cx: &mut Context<RootView>) {
    this.refresh_server_snapshot(cx);
}

pub(super) fn toggle_server_running(this: &mut RootView, cx: &mut Context<RootView>) {
    if this.state.server.busy {
        return;
    }
    let running = this.state.server.snapshot.status.running;
    let settings = if !running {
        match this.state.server.validate_draft() {
            Ok(s) => s,
            Err(err) => {
                this.dispatch(Message::ServerActionError(Some(err)), cx);
                return;
            }
        }
    } else {
        this.state.server.snapshot.settings.clone()
    };
    this.dispatch(Message::ServerBusyChanged(true), cx);
    this.dispatch(Message::ServerActionError(None), cx);
    let store = this.store.clone();
    let seq = this.next_server_seq();
    cx.spawn(async move |this, cx| {
        let result = if !running {
            store.server_start(settings).await.map(|_| ())
        } else {
            store.server_stop().await.map(|_| ())
        };
        let snap = store.server_snapshot().await;
        let _ = this.update(&mut *cx, |v, cx| {
            v.dispatch(Message::ServerBusyChanged(false), cx);
            match result {
                Ok(()) => {
                    let note = if !running {
                        "Server started"
                    } else {
                        "Server stopped"
                    };
                    v.dispatch(Message::ServerActionNotice(Some(note.to_string())), cx);
                }
                Err(e) => v.dispatch(Message::ServerActionError(Some(e)), cx),
            }
            if let Ok(s) = snap {
                v.dispatch(
                    Message::ServerSnapshotLoaded {
                        seq,
                        snapshot: Box::new(s),
                    },
                    cx,
                );
            }
        });
    })
    .detach();
}

pub(super) fn save_server_config(this: &mut RootView, cx: &mut Context<RootView>) {
    if this.state.server.busy {
        return;
    }
    let settings = match this.state.server.validate_draft() {
        Ok(s) => s,
        Err(err) => {
            this.dispatch(Message::ServerActionError(Some(err)), cx);
            return;
        }
    };
    this.dispatch(Message::ServerBusyChanged(true), cx);
    let store = this.store.clone();
    let seq = this.next_server_seq();
    cx.spawn(async move |this, cx| {
        let saved = store.server_save_settings(settings).await;
        let snap = store.server_snapshot().await;
        let _ = this.update(&mut *cx, |v, cx| {
            v.dispatch(Message::ServerBusyChanged(false), cx);
            match saved {
                Ok(()) => {
                    v.dispatch(Message::ServerSaveCompleted, cx);
                    if let Ok(s) = snap {
                        v.dispatch(
                            Message::ServerSnapshotLoaded {
                                seq,
                                snapshot: Box::new(s),
                            },
                            cx,
                        );
                    }
                }
                Err(e) => v.dispatch(Message::ServerActionError(Some(e)), cx),
            }
        });
    })
    .detach();
}

pub(super) fn clear_server_activity(this: &mut RootView, cx: &mut Context<RootView>) {
    let store = this.store.clone();
    let seq = this.next_server_seq();
    cx.spawn(async move |this, cx| {
        let res = store.server_clear_activity().await;
        let snap = store.server_snapshot().await;
        let _ = this.update(&mut *cx, |v, cx| {
            if let Err(e) = res {
                v.dispatch(Message::ServerActionError(Some(e)), cx);
            }
            if let Ok(s) = snap {
                v.dispatch(
                    Message::ServerSnapshotLoaded {
                        seq,
                        snapshot: Box::new(s),
                    },
                    cx,
                );
            }
        });
    })
    .detach();
}

pub(super) fn connect_reviewed_tool(
    this: &mut RootView,
    allow_override: bool,
    cx: &mut Context<RootView>,
) {
    if this.state.server.busy {
        return;
    }
    let Some(tool_id) = this.state.server.review_tool_id.clone() else {
        return;
    };
    this.dispatch(Message::ServerBusyChanged(true), cx);
    this.dispatch(Message::ServerReviewError(None), cx);
    this.dispatch(Message::ServerReviewConflict(None), cx);
    let store = this.store.clone();
    let seq = this.next_server_seq();
    cx.spawn(async move |this, cx| {
        let result = store.server_connect_tool(tool_id, allow_override).await;
        let _ = this.update(&mut *cx, |v, cx| {
            v.dispatch(Message::ServerBusyChanged(false), cx);
            match result {
                Ok(outcome) => {
                    if let Some(conflict) = outcome.conflict {
                        v.dispatch(Message::ServerReviewConflict(Some(conflict)), cx);
                    } else if outcome.connected {
                        v.dispatch(Message::ServerCloseToolModals, cx);
                        v.dispatch(Message::ServerActionNotice(Some(outcome.message)), cx);
                        if let Some(snap) = outcome.snapshot {
                            v.dispatch(
                                Message::ServerSnapshotLoaded {
                                    seq,
                                    snapshot: snap,
                                },
                                cx,
                            );
                        }
                        v.refresh_server_integrations(cx);
                    } else {
                        v.refresh_server_integrations(cx);
                    }
                }
                Err(e) => v.dispatch(Message::ServerReviewError(Some(e)), cx),
            }
        });
    })
    .detach();
}

pub(super) fn disconnect_reviewed_tool(
    this: &mut RootView,
    tool_id: String,
    cx: &mut Context<RootView>,
) {
    if this.state.server.busy {
        return;
    }
    this.dispatch(Message::ServerBusyChanged(true), cx);
    let store = this.store.clone();
    cx.spawn(async move |this, cx| {
        let result = store.server_disconnect_tool(tool_id).await;
        let snap = store.server_snapshot().await;
        let seq = this
            .read_with(cx, |v, _| v.server_seq_counter.saturating_add(1))
            .unwrap_or(1);
        let _ = this.update(&mut *cx, |v, cx| {
            v.server_seq_counter = seq;
            v.dispatch(Message::ServerBusyChanged(false), cx);
            match result {
                Ok(()) => {
                    v.dispatch(Message::ServerReviewConflict(None), cx);
                    v.dispatch(
                        Message::ServerActionNotice(Some(
                            "Disconnected and restored previous settings".to_string(),
                        )),
                        cx,
                    );
                }
                Err(e) => v.dispatch(Message::ServerReviewError(Some(e)), cx),
            }
            if let Ok(s) = snap {
                v.dispatch(
                    Message::ServerSnapshotLoaded {
                        seq,
                        snapshot: Box::new(s),
                    },
                    cx,
                );
            }
            v.refresh_server_integrations(cx);
        });
    })
    .detach();
}

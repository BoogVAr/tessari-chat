//! Settings `SSH hosts` list page and shared SSH buttons/inputs (`SH4`).

use gpui::{
    div, px, AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::input::{Input, InputState};
use gpui_component::{h_flex, v_flex};

use crate::ssh_state::{SshManualForm, ADD_HOST_BUTTON, EMPTY_HELPER, EMPTY_TITLE};
use crate::theme::Theme;

use super::RootView;

/// Text input entities for the manual Add host form and remote directory picker.
pub(crate) struct SshInputs {
    /// Alias / display name input.
    pub name: Entity<InputState>,
    /// Hostname input.
    pub hostname: Entity<InputState>,
    /// Port input (initialized to `"22"`).
    pub port: Entity<InputState>,
    /// Username input.
    pub username: Entity<InputState>,
    /// Identity file path input.
    pub identity: Entity<InputState>,
    /// Remote directory input for chat location picker.
    pub remote_dir: Entity<InputState>,
    /// Set when manual inputs must be reset from default form at render.
    pub sync_manual: bool,
}

impl SshInputs {
    /// Creates input entities with default port `22` and format hints.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<RootView>) -> Self {
        Self {
            name: cx.new(|cx| InputState::new(window, cx).placeholder("my-server")),
            hostname: cx.new(|cx| InputState::new(window, cx).placeholder("192.168.1.10")),
            port: cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder("22");
                s.set_value("22", window, cx);
                s
            }),
            username: cx.new(|cx| InputState::new(window, cx).placeholder("ubuntu")),
            identity: cx.new(|cx| InputState::new(window, cx).placeholder("~/.ssh/id_ed25519")),
            remote_dir: cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder("/srv/app");
                s.set_value("/", window, cx);
                s
            }),
            sync_manual: false,
        }
    }

    pub(crate) fn reset_manual_inputs(&self, window: &mut Window, cx: &mut Context<RootView>) {
        let form = SshManualForm::default();
        self.name
            .update(cx, |s, cx| s.set_value(form.name, window, cx));
        self.hostname
            .update(cx, |s, cx| s.set_value(form.hostname, window, cx));
        self.port
            .update(cx, |s, cx| s.set_value(form.port, window, cx));
        self.username
            .update(cx, |s, cx| s.set_value(form.username, window, cx));
        self.identity
            .update(cx, |s, cx| s.set_value(form.identity_file, window, cx));
    }
}

pub(crate) fn small_button(
    dom_id: String,
    selector: String,
    label: String,
    primary: bool,
    theme: &Theme,
    cx: &mut Context<RootView>,
    on_click: impl Fn(&mut RootView, &mut Context<RootView>) + 'static,
) -> impl IntoElement {
    let t = theme.colors;
    div()
        .id(SharedString::from(dom_id))
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label.clone())
        .cursor_pointer()
        .flex_none()
        .px_2p5()
        .py_1()
        .rounded(px(theme.radius_interactive))
        .bg(if primary {
            t.surface_hover
        } else {
            t.surface_base
        })
        .border_1()
        .border_color(t.border)
        .child(
            div()
                .text_xs()
                .font_weight(if primary {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(t.text_primary)
                .child(label),
        )
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            on_click(this, cx);
            cx.stop_propagation();
        }))
}

pub(crate) fn labeled_input(
    label: &str,
    selector: &str,
    entity: &Entity<InputState>,
    theme: &Theme,
) -> impl IntoElement {
    let t = theme.colors;
    let sel = selector.to_string();
    let dom_id = format!("input-wrap-{selector}");
    v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_primary)
                .child(label.to_string()),
        )
        .child(
            div()
                .id(SharedString::from(dom_id))
                .debug_selector(move || sel.clone())
                .w_full()
                .child(
                    Input::new(entity)
                        .appearance(false)
                        .text_color(t.text_primary),
                ),
        )
}

/// Renders the Settings `SSH` page (`SSH hosts` or `Add host` flow).
pub(crate) fn ssh_screen(
    this: &mut RootView,
    window: &mut Window,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> AnyElement {
    if !this.ssh_ui.hosts_loaded_once {
        this.ssh_ui.hosts_loaded_once = true;
        this.ssh_refresh_hosts(cx);
    }
    if this.ssh_inputs.sync_manual {
        this.ssh_inputs.reset_manual_inputs(window, cx);
        this.ssh_inputs.sync_manual = false;
    }

    if this.ssh_ui.adding_view {
        return super::settings_ssh_add::add_host_view(this, theme, cx).into_any_element();
    }

    let t = theme.colors;
    let header = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(theme.space_3))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::BOLD)
                .text_color(t.text_primary)
                .child("SSH hosts"),
        )
        .child(small_button(
            "ssh-add-host-dom".to_string(),
            "ssh-add-host-btn".to_string(),
            ADD_HOST_BUTTON.to_string(),
            true,
            theme,
            cx,
            |this, cx| this.ssh_open_add_host(cx),
        ));

    let mut body = v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(theme.space_3))
        .child(header);

    if let Some(err) = &this.ssh_ui.general_error {
        body = body.child(
            div()
                .id("ssh-general-error")
                .w_full()
                .text_xs()
                .text_color(t.text_primary)
                .child(format!("Error: {err}")),
        );
    }

    if this.ssh_ui.hosts.is_empty() {
        body = body.child(
            v_flex()
                .id("ssh-empty-card")
                .debug_selector(|| "ssh-empty-card".to_string())
                .w_full()
                .gap(px(theme.space_2))
                .rounded(px(theme.radius_card))
                .border_1()
                .border_color(t.border)
                .bg(t.surface_raised)
                .p_4()
                .child(
                    div()
                        .id("ssh-empty-title")
                        .debug_selector(|| "ssh-empty-title".to_string())
                        .w_full()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.text_primary)
                        .child(EMPTY_TITLE),
                )
                .child(
                    div()
                        .id("ssh-empty-helper")
                        .debug_selector(|| "ssh-empty-helper".to_string())
                        .w_full()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(EMPTY_HELPER),
                ),
        );
    } else {
        for host in &this.ssh_ui.hosts {
            let hid = host.id.clone();
            let status = this.ssh_ui.status_text(&hid);
            let card_sel = format!("ssh-host-card-{hid}");
            let status_sel = format!("ssh-status-{hid}");
            let confirm_open = this.ssh_ui.confirm_delete_id.as_deref() == Some(hid.as_str());
            let mut card = v_flex()
                .id(SharedString::from(format!("ssh-host-dom-{hid}")))
                .debug_selector(move || card_sel.clone())
                .w_full()
                .gap(px(theme.space_2))
                .rounded(px(theme.radius_card))
                .border_1()
                .border_color(t.border)
                .bg(t.surface_raised)
                .p_3()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(theme.space_2))
                        .child(
                            v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(t.text_primary)
                                        .child(host.name.clone()),
                                )
                                .child(div().text_xs().text_color(t.text_secondary).child(
                                    format!("{}  port {}", host.ssh_destination(), host.port),
                                )),
                        )
                        .child(
                            h_flex()
                                .gap(px(theme.space_2))
                                .child(small_button(
                                    format!("ssh-test-dom-{hid}"),
                                    format!("ssh-test-{hid}"),
                                    "Test".to_string(),
                                    false,
                                    theme,
                                    cx,
                                    {
                                        let hid = hid.clone();
                                        move |this, cx| this.ssh_test_host(hid.clone(), cx)
                                    },
                                ))
                                .child(small_button(
                                    format!("ssh-del-dom-{hid}"),
                                    format!("ssh-delete-{hid}"),
                                    "Delete".to_string(),
                                    false,
                                    theme,
                                    cx,
                                    {
                                        let hid = hid.clone();
                                        move |this, cx| this.ssh_request_delete(hid.clone(), cx)
                                    },
                                )),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("ssh-status-dom-{hid}")))
                        .debug_selector(move || status_sel.clone())
                        .w_full()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_secondary)
                        .child(status),
                );

            if confirm_open {
                card =
                    card.child(
                        v_flex()
                            .w_full()
                            .gap(px(theme.space_2))
                            .child(div().w_full().text_xs().text_color(t.text_primary).child(
                                format!(
                                "Delete '{}' from host registry? Remote files are never touched.",
                                host.name
                            ),
                            ))
                            .child(
                                h_flex()
                                    .gap(px(theme.space_2))
                                    .child(small_button(
                                        format!("ssh-confirm-dom-{hid}"),
                                        format!("ssh-confirm-delete-{hid}"),
                                        "Delete host".to_string(),
                                        true,
                                        theme,
                                        cx,
                                        |this, cx| this.ssh_confirm_delete(cx),
                                    ))
                                    .child(small_button(
                                        format!("ssh-cancel-del-dom-{hid}"),
                                        format!("ssh-cancel-delete-{hid}"),
                                        "Cancel".to_string(),
                                        false,
                                        theme,
                                        cx,
                                        |this, cx| this.ssh_cancel_delete(cx),
                                    )),
                            ),
                    );
            }
            body = body.child(card);
        }
    }

    body.into_any_element()
}

//! Key-value row editors for MCP env and headers in the add/edit form.

use gpui::{
    div, px, App, AppContext, Context, Entity, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, SharedString, Styled, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{InputEvent, InputState, Textarea};
use gpui_component::Disableable;
use gpui_component::{h_flex, v_flex};

use crate::app::Message;
use crate::mcp_kv::{parse_kv_rows_loose, serialize_kv_rows, KvKind};
use crate::mcp_state::{McpFormField, McpPageMsg};
use crate::theme::Theme;

use super::server_view::input_box;
use super::RootView;

pub(crate) struct KvRow {
    pub id: u64,
    pub key: Entity<InputState>,
    pub value: Entity<InputState>,
}

pub(crate) struct KvRowsState {
    pub env_rows: Vec<KvRow>,
    pub headers_rows: Vec<KvRow>,
    pub env_raw_open: bool,
    pub headers_raw_open: bool,
    next_id: u64,
}

fn rows_ref(state: &KvRowsState, kind: KvKind) -> &Vec<KvRow> {
    match kind {
        KvKind::Env => &state.env_rows,
        KvKind::Headers => &state.headers_rows,
    }
}

fn rows_mut(state: &mut KvRowsState, kind: KvKind) -> &mut Vec<KvRow> {
    match kind {
        KvKind::Env => &mut state.env_rows,
        KvKind::Headers => &mut state.headers_rows,
    }
}

fn form_field_for(kind: KvKind) -> McpFormField {
    match kind {
        KvKind::Env => McpFormField::Env,
        KvKind::Headers => McpFormField::Headers,
    }
}

fn make_row(
    kind: KvKind,
    id: u64,
    initial_key: &str,
    initial_val: &str,
    window: &mut Window,
    cx: &mut Context<RootView>,
) -> KvRow {
    let key = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(match kind {
            KvKind::Env => "NAME",
            KvKind::Headers => "Header name",
        });
        s.set_value(initial_key.to_string(), window, cx);
        s
    });
    let value = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder("Value");
        s.set_value(initial_val.to_string(), window, cx);
        s
    });
    for entity in [&key, &value] {
        cx.subscribe(entity, move |this, _e, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let pairs = this.mcp_kv_rows.pairs(kind, cx);
                let text = serialize_kv_rows(kind, &pairs);
                this.dispatch(
                    Message::McpPage(McpPageMsg::FormFieldEdited(form_field_for(kind), text)),
                    cx,
                );
            }
        })
        .detach();
    }
    KvRow { id, key, value }
}

impl KvRowsState {
    pub fn new() -> Self {
        Self {
            env_rows: Vec::new(),
            headers_rows: Vec::new(),
            env_raw_open: false,
            headers_raw_open: false,
            next_id: 1,
        }
    }

    pub fn pairs(&self, kind: KvKind, cx: &App) -> Vec<(String, String)> {
        rows_ref(self, kind)
            .iter()
            .map(|r| {
                (
                    r.key.read(cx).value().to_string(),
                    r.value.read(cx).value().to_string(),
                )
            })
            .collect()
    }

    pub fn row_count(&self, kind: KvKind) -> usize {
        rows_ref(self, kind).len()
    }

    #[cfg(test)]
    pub fn row_entities(
        &self,
        kind: KvKind,
        idx: usize,
    ) -> Option<(Entity<InputState>, Entity<InputState>)> {
        rows_ref(self, kind)
            .get(idx)
            .map(|r| (r.key.clone(), r.value.clone()))
    }

    fn next_row_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    fn rebuild_from_text(
        &mut self,
        kind: KvKind,
        text: &str,
        window: &mut Window,
        cx: &mut Context<RootView>,
    ) {
        let parsed = parse_kv_rows_loose(text, kind);
        let mut built = Vec::with_capacity(parsed.len());
        for (k, v) in parsed {
            let id = self.next_row_id();
            built.push(make_row(kind, id, &k, &v, window, cx));
        }
        *rows_mut(self, kind) = built;
    }
}

impl RootView {
    pub(crate) fn add_mcp_kv_row(
        &mut self,
        kind: KvKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.mcp_kv_rows.next_row_id();
        let row = make_row(kind, id, "", "", window, cx);
        let focus_key = row.key.clone();
        rows_mut(&mut self.mcp_kv_rows, kind).push(row);
        let fh = focus_key.focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn remove_mcp_kv_row(&mut self, kind: KvKind, row_id: u64, cx: &mut Context<Self>) {
        rows_mut(&mut self.mcp_kv_rows, kind).retain(|r| r.id != row_id);
        let text = serialize_kv_rows(kind, &self.mcp_kv_rows.pairs(kind, cx));
        self.dispatch(
            Message::McpPage(McpPageMsg::FormFieldEdited(form_field_for(kind), text)),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn toggle_mcp_kv_raw(&mut self, kind: KvKind, cx: &mut Context<Self>) {
        match kind {
            KvKind::Env => self.mcp_kv_rows.env_raw_open = !self.mcp_kv_rows.env_raw_open,
            KvKind::Headers => {
                self.mcp_kv_rows.headers_raw_open = !self.mcp_kv_rows.headers_raw_open
            }
        }
        cx.notify();
    }
}

pub(super) fn sync_kv_rows(this: &mut RootView, window: &mut Window, cx: &mut Context<RootView>) {
    for (kind, want_text) in [
        (KvKind::Env, this.state.mcp.form.env_text.clone()),
        (KvKind::Headers, this.state.mcp.form.headers_text.clone()),
    ] {
        let current_ser = serialize_kv_rows(kind, &this.mcp_kv_rows.pairs(kind, cx));
        if current_ser != want_text {
            this.mcp_kv_rows
                .rebuild_from_text(kind, &want_text, window, cx);
        }
    }
}

fn selector_wrap(id: String, child: impl IntoElement) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(|| id.clone())
        .child(child)
}

fn small_text(text: String, theme: &Theme, secondary: bool) -> gpui::Div {
    div()
        .text_xs()
        .text_color(if secondary {
            theme.colors.text_secondary
        } else {
            theme.colors.text_primary
        })
        .child(text)
}

fn kv_section(
    kind: KvKind,
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::Div {
    let (kind_slug, title, add_label, raw_open, raw_entity) = match kind {
        KvKind::Env => (
            "env",
            "Environment variables",
            "+ Add variable",
            this.mcp_kv_rows.env_raw_open,
            this.mcp_inputs.env.clone(),
        ),
        KvKind::Headers => (
            "headers",
            "Headers",
            "+ Add header",
            this.mcp_kv_rows.headers_raw_open,
            this.mcp_inputs.headers.clone(),
        ),
    };
    let busy = this.state.mcp.busy;
    let count = this.mcp_kv_rows.row_count(kind);

    let mut sec = v_flex()
        .items_start()
        .w_full()
        .min_w(px(0.0))
        .gap(px(theme.space_2))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.colors.text_primary)
                .child(title.to_string()),
        )
        .child(selector_wrap(
            format!("mcp-kv-add-{kind_slug}"),
            Button::new(SharedString::from(format!("mcp-kv-add-btn-{kind_slug}")))
                .label(add_label)
                .disabled(busy)
                .on_click(cx.listener(move |this, _e, window, cx| {
                    this.add_mcp_kv_row(kind, window, cx);
                })),
        ));

    if count == 0 {
        sec = sec.child(small_text(
            match kind {
                KvKind::Env => "No environment variables yet. Use + Add variable to add a pair.",
                KvKind::Headers => "No headers yet. Use + Add header to add a pair.",
            }
            .to_string(),
            theme,
            true,
        ));
    } else {
        sec = sec.child(
            h_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(theme.space_2))
                .child(div().flex_1().min_w(px(0.0)).child(small_text(
                    "Name".to_string(),
                    theme,
                    true,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(small_text(
                    "Value".to_string(),
                    theme,
                    true,
                )))
                .child(small_text("Action".to_string(), theme, true)),
        );
        let row_items: Vec<(usize, u64, Entity<InputState>, Entity<InputState>)> =
            rows_ref(&this.mcp_kv_rows, kind)
                .iter()
                .enumerate()
                .map(|(i, r)| (i, r.id, r.key.clone(), r.value.clone()))
                .collect();
        for (idx, row_id, k_ent, v_ent) in row_items {
            let inner_row = h_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(theme.space_2))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(input_box(&k_ent, theme)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(input_box(&v_ent, theme)),
                )
                .child(selector_wrap(
                    format!("mcp-kv-remove-{kind_slug}-{idx}"),
                    Button::new(SharedString::from(format!(
                        "mcp-kv-remove-btn-{kind_slug}-{idx}"
                    )))
                    .label("Remove")
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _e, _window, cx| {
                        this.remove_mcp_kv_row(kind, row_id, cx);
                    })),
                ));
            sec = sec.child(selector_wrap(
                format!("mcp-kv-row-{kind_slug}-{idx}"),
                inner_row,
            ));
        }
    }

    sec = sec.child(selector_wrap(
        format!("mcp-{kind_slug}-raw-toggle"),
        Button::new(SharedString::from(format!(
            "mcp-{kind_slug}-raw-toggle-btn"
        )))
        .ghost()
        .label(if raw_open {
            "Hide raw KEY=VALUE editor"
        } else {
            "Show raw KEY=VALUE editor"
        })
        .on_click(cx.listener(move |this, _e, _window, cx| {
            this.toggle_mcp_kv_raw(kind, cx);
        })),
    ));

    if raw_open {
        sec = sec.child(
            div()
                .w_full()
                .rounded(px(theme.radius_interactive))
                .border_1()
                .border_color(theme.colors.border)
                .bg(theme.colors.surface_base)
                .p_2()
                .child(
                    Textarea::new(&raw_entity)
                        .appearance(false)
                        .text_color(theme.colors.text_primary)
                        .h(px(88.0)),
                ),
        );
    }
    sec
}

pub(super) fn env_fields_view(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::Div {
    kv_section(KvKind::Env, this, theme, cx)
}

pub(super) fn headers_fields_view(
    this: &RootView,
    theme: &Theme,
    cx: &mut Context<RootView>,
) -> gpui::Div {
    kv_section(KvKind::Headers, this, theme, cx)
}

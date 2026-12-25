//! Input entities and nonblocking sync for the MCP Market tab search and card fields.

use std::collections::BTreeMap;

use gpui::{AppContext, Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};

use crate::app::Message;
use crate::mcp_market::{market_field_key, McpMarketMsg, MCP_CATALOG, MCP_PATH_ARG_KEY};
use crate::mcp_state::McpPageMsg;

use super::RootView;

pub(crate) struct McpMarketInputs {
    pub search: Entity<InputState>,
    pub fields: BTreeMap<String, Entity<InputState>>,
}

impl McpMarketInputs {
    pub fn new(window: &mut Window, cx: &mut Context<RootView>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("memory, fetch, github..."));
        cx.subscribe(&search, |this, e, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = e.read(cx).value().to_string();
                this.dispatch(
                    Message::McpPage(McpPageMsg::Market(McpMarketMsg::QueryChanged(text))),
                    cx,
                );
            }
        })
        .detach();

        let mut fields = BTreeMap::new();
        for entry in MCP_CATALOG {
            for s in entry.env_secrets {
                add_field_entity(entry.id, s.key, "Secret value", window, cx, &mut fields);
            }
            if let Some(label) = entry.path_arg_label {
                add_field_entity(entry.id, MCP_PATH_ARG_KEY, label, window, cx, &mut fields);
            }
        }
        Self { search, fields }
    }

    pub fn field_entity(&self, entry_id: &str, key: &str) -> Option<Entity<InputState>> {
        self.fields.get(&market_field_key(entry_id, key)).cloned()
    }
}

fn add_field_entity(
    entry_id: &str,
    key: &str,
    placeholder: &str,
    window: &mut Window,
    cx: &mut Context<RootView>,
    out: &mut BTreeMap<String, Entity<InputState>>,
) {
    let fkey = market_field_key(entry_id, key);
    let entity = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_string()));
    let (eid, fkey_for_msg) = (entry_id.to_string(), key.to_string());
    cx.subscribe(&entity, move |this, e, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            let value = e.read(cx).value().to_string();
            this.dispatch(
                Message::McpPage(McpPageMsg::Market(McpMarketMsg::FieldEdited {
                    entry_id: eid.clone(),
                    key: fkey_for_msg.clone(),
                    value,
                })),
                cx,
            );
        }
    })
    .detach();
    out.insert(fkey, entity);
}

fn sync_input(
    entity: &Entity<InputState>,
    want: &str,
    window: &mut Window,
    cx: &mut Context<RootView>,
) {
    if entity.read(cx).value().as_ref() != want {
        entity.update(cx, |i, cx| i.set_value(want.to_string(), window, cx));
    }
}

pub(crate) fn sync_market_inputs(
    this: &mut RootView,
    window: &mut Window,
    cx: &mut Context<RootView>,
) {
    let want_q = this.state.mcp.market.query.clone();
    sync_input(&this.mcp_market_inputs.search, &want_q, window, cx);
    let pairs: Vec<(Entity<InputState>, String)> = this
        .mcp_market_inputs
        .fields
        .iter()
        .map(|(k, e)| {
            let want = this
                .state
                .mcp
                .market
                .field_values
                .get(k)
                .map(String::as_str)
                .unwrap_or("")
                .to_string();
            (e.clone(), want)
        })
        .collect();
    for (entity, want) in pairs {
        sync_input(&entity, &want, window, cx);
    }
}

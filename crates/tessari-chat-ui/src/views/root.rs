//! Root window view: typed state transitions + bounded workers, no awaits on the UI path.

use std::sync::Arc;

use gpui::{
    div, px, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use tessari_chat_core::chats::Chat;
use tessari_chat_types::ChatId;

use crate::app::{AppState, Message};
use crate::theme::Theme;

/// Storage port the composition root injects (keeps the UI free of storage deps).
#[async_trait::async_trait]
pub trait ChatStore: Send + Sync {
    /// Loads conversations, most recent first.
    async fn load_chats(&self) -> std::result::Result<Vec<Chat>, String>;
    /// Persists a new conversation and returns it.
    async fn create_chat(&self) -> std::result::Result<Chat, String>;
    /// Persists a user message in the conversation.
    async fn append_user_message(
        &self,
        chat_id: ChatId,
        content: String,
    ) -> std::result::Result<Chat, String>;
    /// Display label of the active engine's model.
    async fn engine_label(&self) -> String;

    /// Streams an assistant reply: persists user + assistant messages,
    /// yielding engine events (token deltas and usage) as they arrive.
    fn stream_reply(
        &self,
        chat_id: ChatId,
        content: String,
    ) -> futures::stream::BoxStream<'static, std::result::Result<StreamEvent, String>>;
}

/// Events of a streaming reply.
#[derive(Debug, Clone)]
pub enum StreamEvent {
    /// A chunk of assistant text.
    Token(String),
    /// Final usage statistics.
    Usage {
        /// Prompt tokens.
        prompt_tokens: u64,
        /// Completion tokens.
        completion_tokens: u64,
    },
    /// Conversation state after persistence.
    Chat(Chat),
}

/// Root view: owns the ephemeral UI state and drives the layout.
pub struct RootView {
    state: AppState,
    store: Arc<dyn ChatStore>,
    composer: Entity<InputState>,
}

impl RootView {
    /// Creates the view, wires the composer input and starts the initial load.
    pub fn new(store: Arc<dyn ChatStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer =
            cx.new(|cx| InputState::new(window, cx).placeholder("Load a model to start chatting…"));
        cx.subscribe(&composer, |this, _, _event: &InputEvent, cx| {
            let text = this.composer.read(cx).value().to_string();
            this.dispatch(Message::DraftChanged(text), cx);
        })
        .detach();
        let view = Self {
            state: AppState::default(),
            store: store.clone(),
            composer,
        };
        view.reload_chats(cx);
        let store = view.store.clone();
        cx.spawn(async move |this, cx| {
            let label = store.engine_label().await;
            let _ = this.update(&mut *cx, |this, cx| {
                this.dispatch(Message::EngineLabel(label), cx)
            });
        })
        .detach();
        view
    }

    fn theme(&self) -> Theme {
        Theme::dark()
    }

    fn dispatch(&mut self, message: Message, cx: &mut Context<Self>) {
        self.state.update(message);
        cx.notify();
    }

    fn reload_chats(&self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = store.load_chats().await;
            let message = match result {
                Ok(chats) => Message::ChatsLoaded(chats),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    fn new_chat(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.dispatch(Message::NewChat, cx);
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let message = match store.create_chat().await {
                Ok(chat) => Message::ChatUpserted(chat),
                Err(error) => Message::Error(error),
            };
            let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
        })
        .detach();
    }

    /// Sends the draft and streams the assistant reply.
    fn send(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.state.draft.trim().to_string();
        if draft.is_empty() {
            return;
        }
        let chat_id = self
            .state
            .current
            .or_else(|| self.state.chats.first().map(|chat| chat.id()));
        let store = self.store.clone();
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.dispatch(Message::DraftChanged(String::new()), cx);
        cx.spawn(async move |this, cx| {
            let chat_id = match chat_id {
                Some(id) => id,
                None => match store.create_chat().await {
                    Ok(chat) => chat.id(),
                    Err(error) => {
                        let _ = this.update(&mut *cx, |this, cx| {
                            this.dispatch(Message::Error(error), cx)
                        });
                        return;
                    }
                },
            };
            {
                let store = store.clone();
                let draft = draft.clone();
                let _ = this.update(&mut *cx, |this, cx| {
                    this.dispatch(Message::ReplyStarted, cx)
                });
                let mut stream = store.stream_reply(chat_id, draft);
                use futures::StreamExt;
                while let Some(event) = stream.next().await {
                    let message = match event {
                        Ok(StreamEvent::Token(delta)) => Message::ReplyToken { delta },
                        Ok(StreamEvent::Usage {
                            prompt_tokens,
                            completion_tokens,
                        }) => Message::ReplyUsage {
                            prompt_tokens,
                            completion_tokens,
                        },
                        Ok(StreamEvent::Chat(chat)) => Message::ChatUpserted(chat),
                        Err(error) => Message::Error(error),
                    };
                    let done = matches!(message, Message::ReplyFinished);
                    let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
                    if done {
                        break;
                    }
                }
                let _ = this.update(&mut *cx, |this, cx| {
                    this.dispatch(Message::ReplyFinished, cx)
                });
            }
        })
        .detach();
    }
}

fn composer_bar(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    h_flex()
        .w_full()
        .rounded(px(theme.radius_composer))
        .bg(t.surface_raised)
        .border_1()
        .border_color(t.border)
        .p_3()
        .items_center()
        .gap(px(theme.space_2))
        .child(Input::new(&this.composer).w_full())
        .child(
            Button::new("send-conversation")
                .primary()
                .label("Send")
                .on_click(cx.listener(|this, event, window, cx| this.send(event, window, cx))),
        )
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

impl Render for RootView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme();
        let t = theme.colors;
        let current = self.state.current_chat().cloned();

        let sidebar = v_flex()
            .w(px(260.0))
            .h_full()
            .bg(t.surface_raised)
            .border_r_1()
            .border_color(t.border)
            .p_4()
            .gap(px(theme.space_3))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(theme.space_2))
                            .child(
                                gpui::svg()
                                    .data(include_bytes!("../../assets/logo-mark-light.svg"))
                                    .size(px(22.0)),
                            )
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text_primary)
                                    .child("tessari"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_secondary)
                            .child(tessari_chat_constants::APP_VERSION),
                    ),
            )
            .child(
                Button::new("new-chat")
                    .primary()
                    .label("New chat")
                    .w_full()
                    .on_click(
                        cx.listener(|this, event, window, cx| this.new_chat(event, window, cx)),
                    ),
            )
            .child(div().text_xs().text_color(t.text_secondary).child("CHATS"))
            .child(
                v_flex().gap(px(theme.space_1)).children(
                    self.state
                        .visible_chats()
                        .map(|chat| {
                            let selected = current.as_ref().is_some_and(|c| c.id() == chat.id());
                            let id = chat.id();
                            div()
                                .id(SharedString::from(format!("chat-{}", chat.id())))
                                .role(Role::Button)
                                .rounded(px(theme.radius_interactive))
                                .px_3()
                                .py_2()
                                .cursor_pointer()
                                .bg(if selected {
                                    t.surface_hover
                                } else {
                                    gpui::transparent_black()
                                })
                                .text_color(t.text_primary)
                                .text_sm()
                                .child(chat.title().to_string())
                                .on_click(cx.listener(move |this, _event, _window, cx| {
                                    this.dispatch(Message::SelectChat(id), cx);
                                }))
                        })
                        .collect::<Vec<_>>(),
                ),
            );

        let engine_label = self
            .state
            .engine_label
            .clone()
            .unwrap_or_else(|| "No model loaded".to_string());
        let conversation = match current.clone() {
            Some(chat) => v_flex()
                .flex_1()
                .h_full()
                .p_6()
                .gap(px(theme.space_4))
                .child(
                    h_flex().items_center().justify_between().child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text_primary)
                            .child(chat.title().to_string()),
                    ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(theme.space_3))
                        .overflow_hidden()
                        .children(self.state.streaming.as_ref().map(|reply| {
                            h_flex()
                                .gap(px(theme.space_2))
                                .items_end()
                                .child(
                                    div()
                                        .rounded(px(theme.radius_card))
                                        .px_4()
                                        .py_3()
                                        .max_w(px(640.0))
                                        .bg(t.surface_raised)
                                        .text_color(t.text_primary)
                                        .text_sm()
                                        .child(if reply.text.is_empty() {
                                            "…".to_string()
                                        } else {
                                            reply.text.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.text_secondary)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(format!(
                                            "{:.1} tok/s",
                                            reply.tokens_per_second(now_millis())
                                        )),
                                )
                        }))
                        .children(chat.messages().iter().map(|message| {
                            let (background, color) = match message.role() {
                                tessari_chat_core::chats::Role::User => {
                                    (t.accent, t.text_on_accent)
                                }
                                _ => (t.surface_raised, t.text_primary),
                            };
                            div()
                                .rounded(px(theme.radius_card))
                                .px_4()
                                .py_3()
                                .max_w(px(640.0))
                                .bg(background)
                                .text_color(color)
                                .text_sm()
                                .child(message.content().to_string())
                        }))
                        .child(composer_bar(self, &theme, cx)),
                )
                .into_any_element(),
            None => v_flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap(px(theme.space_6))
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child("What do we start with?"),
                )
                .child(
                    div()
                        .max_w(px(560.0))
                        .w_full()
                        .rounded(px(theme.radius_composer))
                        .bg(t.surface_raised)
                        .border_1()
                        .border_color(t.border)
                        .p_4()
                        .child(Input::new(&self.composer).w_full())
                        .child(h_flex().mt_2().justify_end().child(
                            Button::new("send").primary().label("Send").on_click(
                                cx.listener(|this, event, window, cx| this.send(event, window, cx)),
                            ),
                        )),
                )
                .into_any_element(),
        };

        let error_banner = self.state.last_error.as_ref().map(|error| {
            h_flex()
                .w_full()
                .rounded(px(theme.radius_interactive))
                .bg(t.error.opacity(0.15))
                .px_3()
                .py_2()
                .justify_between()
                .items_center()
                .child(div().text_sm().text_color(t.error).child(error.clone()))
                .child(
                    Button::new("dismiss-error")
                        .ghost()
                        .label("Dismiss")
                        .on_click(cx.listener(|this, _event, _window, cx| {
                            this.dispatch(Message::DismissError, cx);
                        })),
                )
        });

        div()
            .size_full()
            .bg(t.surface_base)
            .text_color(t.text_primary)
            .child(
                h_flex().size_full().child(sidebar).child(
                    v_flex()
                        .flex_1()
                        .h_full()
                        .child(
                            h_flex()
                                .w_full()
                                .p_3()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(t.border)
                                .child(match &current {
                                    Some(chat) => div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.text_primary)
                                        .child(chat.title().to_string()),
                                    None => div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.text_primary)
                                        .child("New conversation"),
                                })
                                .child(
                                    h_flex()
                                        .gap(px(theme.space_2))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(t.text_secondary)
                                                .child(engine_label.clone()),
                                        )
                                        .child(
                                            Button::new("choose-model")
                                                .outline()
                                                .label("Choose a model"),
                                        ),
                                ),
                        )
                        .children(error_banner)
                        .child(conversation),
                ),
            )
    }
}

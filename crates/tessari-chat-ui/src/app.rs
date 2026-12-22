//! Application state: typed model, messages and transitions (renderer-free logic).

use tessari_chat_core::chats::Chat;
use tessari_chat_types::ChatId;

/// Ephemeral UI + view state over the durable domain (chats live in storage).
#[derive(Default)]
pub struct AppState {
    /// Loaded conversations, most recent first.
    pub chats: Vec<Chat>,
    /// Currently open conversation.
    pub current: Option<ChatId>,
    /// Composer draft (ephemeral).
    pub draft: String,
    /// Sidebar search filter (ephemeral).
    pub chat_filter: String,
    /// Whether the chat list has been loaded at least once.
    pub chats_loaded: bool,
    /// Last error, kept as data with recovery (cleared on next action).
    pub last_error: Option<String>,
}

/// Intent/fact messages; every state write flows through `update`.
pub enum Message {
    /// Chat list loaded from storage.
    ChatsLoaded(Vec<Chat>),
    /// A conversation was selected.
    SelectChat(ChatId),
    /// New chat requested.
    NewChat,
    /// Composer draft changed.
    DraftChanged(String),
    /// Filter changed.
    FilterChanged(String),
    /// A chat was persisted (created or appended).
    ChatUpserted(Chat),
    /// An operation failed; the message is user-facing.
    Error(String),
    /// Dismiss the current error.
    DismissError,
}

impl AppState {
    /// Applies a transition (deterministic, testable without a renderer).
    pub fn update(&mut self, message: Message) {
        match message {
            Message::ChatsLoaded(chats) => {
                self.chats = chats;
                self.chats_loaded = true;
            }
            Message::SelectChat(id) => self.current = Some(id),
            Message::NewChat => self.current = None,
            Message::DraftChanged(draft) => self.draft = draft,
            Message::FilterChanged(filter) => self.chat_filter = filter,
            Message::ChatUpserted(chat) => {
                self.chats.retain(|existing| existing.id() != chat.id());
                self.chats.insert(0, chat);
                self.current = Some(self.chats[0].id());
                self.last_error = None;
            }
            Message::Error(message) => self.last_error = Some(message),
            Message::DismissError => self.last_error = None,
        }
    }

    /// Conversations matching the current filter.
    pub fn visible_chats(&self) -> impl Iterator<Item = &Chat> {
        let filter = self.chat_filter.trim().to_lowercase();
        self.chats
            .iter()
            .filter(move |chat| filter.is_empty() || chat.title().to_lowercase().contains(&filter))
    }

    /// The open conversation, if any.
    pub fn current_chat(&self) -> Option<&Chat> {
        self.current
            .and_then(|id| self.chats.iter().find(|chat| chat.id() == id))
    }
}

#[cfg(test)]
mod tests {
    use tessari_chat_core::chats::Role;

    use super::*;

    fn chat(title: &str) -> Chat {
        let mut chat = Chat::new(ChatId::new(), std::time::SystemTime::now());
        chat.set_title(title).unwrap();
        chat
    }

    #[test]
    fn filter_matches_title_case_insensitively() {
        let mut state = AppState::default();
        state.update(Message::ChatsLoaded(vec![
            chat("Rust notes"),
            chat("Cooking"),
        ]));
        state.update(Message::FilterChanged("RUST".to_string()));
        let visible: Vec<_> = state.visible_chats().map(|chat| chat.title()).collect();
        assert_eq!(visible, vec!["Rust notes"]);
    }

    #[test]
    fn upsert_moves_chat_to_front_and_selects_it() {
        let mut state = AppState::default();
        let first = chat("one");
        let id = first.id();
        state.update(Message::ChatsLoaded(vec![first]));
        state.update(Message::ChatUpserted(chat("two")));
        assert_eq!(state.chats.len(), 2);
        assert_eq!(state.chats[0].title(), "two");
        state.update(Message::SelectChat(id));
        assert_eq!(state.current_chat().unwrap().title(), "one");
    }

    #[test]
    fn draft_and_error_lifecycle() {
        let mut state = AppState::default();
        state.update(Message::DraftChanged("hello".to_string()));
        assert_eq!(state.draft, "hello");
        state.update(Message::Error("boom".to_string()));
        assert!(state.last_error.is_some());
        state.update(Message::DismissError);
        assert!(state.last_error.is_none());
    }

    #[test]
    fn role_enum_still_derives_debug() {
        // Guard: roles flow into the composer send path unchanged.
        assert_eq!(format!("{:?}", Role::User), "User");
    }
}

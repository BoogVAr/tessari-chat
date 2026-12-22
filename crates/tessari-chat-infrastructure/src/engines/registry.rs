//! Engine registry: named engine instances.

use std::collections::HashMap;
use std::sync::Arc;

use tessari_chat_core::engines::Engine;
use tessari_chat_types::EngineId;

/// Registry of configured engines.
#[derive(Default)]
pub struct EngineRegistry {
    engines: HashMap<EngineId, Arc<dyn Engine>>,
}

impl EngineRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an engine under its id (replaces an existing entry with the same id).
    pub fn register(&mut self, id: EngineId, engine: Arc<dyn Engine>) {
        self.engines.insert(id, engine);
    }

    /// Looks an engine up by id.
    pub fn get(&self, id: &EngineId) -> Option<Arc<dyn Engine>> {
        self.engines.get(id).cloned()
    }

    /// Ids of every registered engine.
    pub fn ids(&self) -> impl Iterator<Item = &EngineId> {
        self.engines.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Noop;

    impl Engine for Noop {
        fn stream_chat(
            &self,
            _request: tessari_chat_core::engines::ChatRequest,
        ) -> futures::stream::BoxStream<
            '_,
            tessari_chat_core::Result<tessari_chat_core::engines::EngineEvent>,
        > {
            Box::pin(futures::stream::empty())
        }
    }

    #[test]
    fn registers_and_replaces() {
        let mut registry = EngineRegistry::new();
        let id = EngineId::new("a");
        assert!(registry.get(&id).is_none());
        registry.register(id.clone(), Arc::new(Noop));
        assert!(registry.get(&id).is_some());
        assert_eq!(registry.ids().count(), 1);
    }
}

//! Trait resolving the currently loaded active model for each request.

use std::future::Future;
use std::sync::Arc;

use futures::future::BoxFuture;
use tessari_chat_core::engines::Engine;
use tessari_chat_types::EngineId;

#[derive(Clone)]
pub struct LoadedModel {
    pub engine: Arc<dyn Engine>,
    pub engine_id: EngineId,
    pub label: String,
    pub context_window: Option<u64>,
}

pub trait ModelProvider: Send + Sync {
    fn current_model(&self) -> BoxFuture<'static, Option<LoadedModel>>;
}

impl<F, Fut> ModelProvider for F
where
    F: Fn() -> Fut + Send + Sync,
    Fut: Future<Output = Option<LoadedModel>> + Send + 'static,
{
    fn current_model(&self) -> BoxFuture<'static, Option<LoadedModel>> {
        Box::pin(self())
    }
}

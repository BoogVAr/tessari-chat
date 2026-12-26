//! Plugins domain: persisted plugin registry, toggles and per-item disables.

mod entity;
mod model;
mod repository;
mod service;
mod tessarikv;
#[cfg(test)]
mod tests;

pub(crate) use entity::PluginEntity;
pub use model::{NewPlugin, PluginOrigin, PluginRecord};
pub(crate) use repository::PluginsRepository;
pub use service::PluginsService;
pub(crate) use tessarikv::TessariKvPluginsRepository;

/// Options for the plugins keyspace (small config payloads).
pub(crate) fn keyspace_options() -> ::tessarikv::KeyspaceOptions {
    ::tessarikv::KeyspaceOptions::point_lookup()
}

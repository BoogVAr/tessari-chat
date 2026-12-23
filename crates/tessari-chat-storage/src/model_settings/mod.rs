//! Model-settings domain: per-model launch preferences in the database.

mod entity;
#[cfg(test)]
mod memory;
mod repository;
mod service;
mod tessarikv;

pub(crate) use entity::ModelSettingsEntity;
#[cfg(test)]
pub(crate) use memory::MemoryModelSettingsRepository;
pub(crate) use repository::ModelSettingsRepository;
pub use service::{ModelSettingsRecord, ModelSettingsService};
pub(crate) use tessarikv::TessariKvModelSettingsRepository;

/// Options for the model-settings keyspace (small metadata payloads).
pub(crate) fn keyspace_options() -> ::tessarikv::KeyspaceOptions {
    ::tessarikv::KeyspaceOptions::point_lookup()
}

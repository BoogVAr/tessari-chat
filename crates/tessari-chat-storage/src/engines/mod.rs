//! Engines domain: the on-disk registry of installed inference engines.

mod entity;
#[cfg(test)]
mod memory;
mod repository;
mod service;
mod tessarikv;

pub(crate) use entity::EngineEntity;
#[cfg(test)]
pub(crate) use memory::MemoryEngineRepository;
pub(crate) use repository::EngineRepository;
pub use service::{EngineKind, EngineRecord, EnginesService};
pub(crate) use tessarikv::TessariKvEngineRepository;

/// Options for the engines keyspace (small metadata payloads).
pub(crate) fn keyspace_options() -> ::tessarikv::KeyspaceOptions {
    ::tessarikv::KeyspaceOptions::point_lookup()
}

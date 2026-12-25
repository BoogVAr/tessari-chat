//! Skills domain: the on-disk registry of chat/tool skills.

mod entity;
#[cfg(test)]
mod memory;
mod repository;
mod service;
mod tessarikv;
#[cfg(test)]
mod toggle_tests;

pub(crate) use entity::SkillEntity;
#[cfg(test)]
pub(crate) use memory::MemorySkillRepository;
pub(crate) use repository::SkillRepository;
pub use service::{ScannedSkill, SkillRecord, SkillSource, SkillsService};
pub(crate) use tessarikv::TessariKvSkillRepository;

/// Options for the skills keyspace (small metadata payloads).
pub(crate) fn keyspace_options() -> ::tessarikv::KeyspaceOptions {
    ::tessarikv::KeyspaceOptions::point_lookup()
}

//! Settings persistence domain: every application setting lives in the database.

#[cfg(test)]
mod memory;
mod repository;
mod service;
mod tessarikv;

#[cfg(test)]
pub(crate) use memory::MemorySettingsRepository;
pub(crate) use repository::SettingsRepository;
pub use service::SettingsService;
pub(crate) use tessarikv::TessariKvSettingsRepository;

//! SSH hosts domain: persisted SSH connection profiles in TessariKV.

mod entity;
#[cfg(test)]
mod reopen_tests;
mod repository;
mod service;
mod tessarikv;

pub(crate) use repository::SshHostsRepository;
pub use service::SshHostService;
pub(crate) use tessarikv::TessariKvSshHostsRepository;

/// Options for the SSH hosts keyspace (small config payloads).
pub(crate) fn keyspace_options() -> ::tessarikv::KeyspaceOptions {
    ::tessarikv::KeyspaceOptions::point_lookup()
}

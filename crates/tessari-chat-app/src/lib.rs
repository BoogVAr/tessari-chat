//! Binary support library: composition root types.

#[cfg(test)]
mod b6_subagent_tests;
#[cfg(test)]
mod b6_support;
#[cfg(test)]
mod b6_workflow_tests;
mod child_agent;
mod delegation_loop;
mod error;
mod loop_guard;
pub mod runtime;
mod server_bridge;
pub mod store;
mod subagents;
pub(crate) mod tool_gate;
mod workflow_bridge_util;
mod workflow_runner;

pub use error::{Error, Result};
pub use runtime::{bridge, tokio_runtime};
pub use store::{llama_server_binary, ActiveEngine, StorageServices, StorageStore};

#[cfg(test)]
static GLOBAL_SHUTDOWN_TEST_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Serializes tests that trigger process-global `store.shutdown()` job/terminal kills with tests owning live jobs.
#[cfg(test)]
pub(crate) fn global_shutdown_test_serial() -> &'static tokio::sync::Mutex<()> {
    &GLOBAL_SHUTDOWN_TEST_SERIAL
}

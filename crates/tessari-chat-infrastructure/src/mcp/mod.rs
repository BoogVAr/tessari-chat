//! MCP client protocol and configuration helpers.

pub mod client;
pub mod config;
mod config_entry;
mod config_export;
mod config_oauth;
pub mod encoding;
pub mod error;
pub mod headers;
pub mod jsonrpc;
pub mod oauth_pkce;
pub mod sse;
pub mod stdio;
mod stdio_connect;
mod stdio_io;

#[cfg(test)]
mod config_oauth_export_tests;
#[cfg(test)]
mod config_tests;
#[cfg(test)]
mod stdio_fixture_py;
#[cfg(test)]
mod stdio_lifecycle_tests;
#[cfg(test)]
mod stdio_pure_tests;
#[cfg(test)]
mod stdio_tests;

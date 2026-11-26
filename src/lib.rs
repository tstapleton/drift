//! drift: show what exists on this machine but not on the remote.
//!
//! The binary in `main.rs` is a thin wrapper; the logic lives here so
//! integration tests can call it directly.

pub mod discovery;
pub mod filter;
pub mod git;
pub mod json;
pub mod output;
pub mod pool;
pub mod repos;
pub mod status;

pub mod config;
#[cfg(test)]
mod test_support;

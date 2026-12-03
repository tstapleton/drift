//! drift: show how this machine has drifted from its git remotes and the
//! dotfiles repo.
//!
//! The binary in `main.rs` is a thin wrapper; the logic lives here so
//! integration tests can call it directly.

pub mod adopt;
pub mod config;
pub mod discovery;
pub mod dotfiles;
pub mod filter;
pub mod fs;
pub mod git;
pub mod json;
pub mod lines;
pub mod list_output;
pub mod outdated;
pub mod output;
pub mod pool;
pub mod repos;
pub mod software;
pub mod status;

#[cfg(test)]
mod test_support;

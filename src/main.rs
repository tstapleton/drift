//! drift: show what exists on this machine but not on the remote.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Show what exists on this machine but not on the remote.
///
/// With no subcommand, drift runs every check.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check git repos and worktrees for local-only work.
    Repos,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Some(Command::Repos) => repos(),
        None => run_all(),
    }
}

/// Runs every check. Only `repos` exists so far.
fn run_all() -> ExitCode {
    repos()
}

/// The `repos` check. Not implemented yet; finds nothing.
fn repos() -> ExitCode {
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}

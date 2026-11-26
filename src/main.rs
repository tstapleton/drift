//! drift: show what exists on this machine but not on the remote.

use std::error::Error;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use drift::git::GitCli;
use drift::output::{RenderOptions, render};
use drift::repos::{CheckError, DEFAULT_CONCURRENCY, check};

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

    let result = match cli.command {
        Some(Command::Repos) => repos(),
        None => run_all(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            report_error(&err);
            ExitCode::from(2)
        }
    }
}

/// Something stopped drift from finishing a check.
#[derive(Debug, thiserror::Error)]
enum AppError {
    #[error("HOME is not set, so drift can't find ~/code")]
    NoHome,

    #[error("the system clock is before 1970")]
    Clock,

    #[error("could not write the report")]
    Write(#[source] io::Error),

    #[error(transparent)]
    Check(#[from] CheckError),
}

/// Runs every check. Only `repos` exists so far.
fn run_all() -> Result<(), AppError> {
    repos()
}

/// The `repos` check, printed as a tree.
fn repos() -> Result<(), AppError> {
    // Until the config file exists (build step 8), the root is ~/code.
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or(AppError::NoHome)?;
    let roots = [PathBuf::from(home).join("code")];

    let reports = check(&GitCli::new(), &roots, DEFAULT_CONCURRENCY)?;
    let options = RenderOptions {
        now: now()?,
        max_listed: 5,
    };
    print(&render(&reports, &options))
}

/// Seconds since the Unix epoch.
fn now() -> Result<i64, AppError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AppError::Clock)?;
    i64::try_from(elapsed.as_secs()).map_err(|_| AppError::Clock)
}

/// Writes to stdout through `anstream`, which drops color codes when stdout
/// isn't a terminal or `NO_COLOR` is set. A closed pipe (`drift | head`) is
/// not an error.
fn print(text: &str) -> Result<(), AppError> {
    let mut stdout = anstream::stdout();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Err(err) if err.kind() != io::ErrorKind::BrokenPipe => Err(AppError::Write(err)),
        _ => Ok(()),
    }
}

/// Prints an error and each of its causes to stderr.
fn report_error(err: &dyn Error) {
    let mut message = format!("drift: {err}");
    let mut source = err.source();
    while let Some(cause) = source {
        // Writing to a String can't fail.
        let _ = write!(message, "\n  caused by: {cause}");
        source = cause.source();
    }
    anstream::eprintln!("{message}");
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

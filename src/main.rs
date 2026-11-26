//! drift: show what exists on this machine but not on the remote.

use std::error::Error;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use anstream::ColorChoice;
use clap::{Args, Parser, Subcommand, ValueEnum};
use drift::config::{self, ConfigError, ReposSettings};
use drift::filter::Pattern;
use drift::git::GitCli;
use drift::json;
use drift::output::{RenderOptions, render};
use drift::repos::{CheckError, check};
use drift::status::RepoReport;
use serde::Serialize;

const EXIT_CODES: &str = "\
Exit codes:
  0  nothing exists only on this machine
  1  local-only work found
  2  error";

/// Show what exists on this machine but not on the remote.
///
/// With no subcommand, drift runs every check.
#[derive(Debug, Parser)]
#[command(version, about, after_help = EXIT_CODES)]
struct Cli {
    /// Print JSON instead of the tree.
    #[arg(long, global = true)]
    json: bool,

    /// When to use color.
    #[arg(long, global = true, value_enum, value_name = "WHEN", default_value_t = ColorWhen::Auto)]
    color: ColorWhen,

    #[arg(
        long,
        global = true,
        value_name = "PATH",
        help = "Config file to use instead of $XDG_CONFIG_HOME/drift/config.toml \
                (or ~/.config/drift/config.toml). It must exist."
    )]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ColorWhen {
    #[value(help = "Color when stdout is a terminal and NO_COLOR is not set")]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check git repos and worktrees for local-only work.
    #[command(after_help = EXIT_CODES)]
    Repos(ReposArgs),
}

#[derive(Debug, Args)]
struct ReposArgs {
    /// Only check these: an owner, a repo name (any owner), or owner/repo.
    #[arg(value_name = "FILTER", value_parser = Pattern::parse)]
    filters: Vec<Pattern>,
}

/// What a check found. Ordered so the highest one decides the exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Clear,
    LocalOnly,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.color {
        ColorWhen::Auto => ColorChoice::Auto,
        ColorWhen::Always => ColorChoice::Always,
        ColorWhen::Never => ColorChoice::Never,
    }
    .write_global();

    let result = match &cli.command {
        Some(Command::Repos(args)) => run_repos(&cli, &args.filters),
        None => run_all(&cli),
    };
    match result {
        Ok(Outcome::Clear) => ExitCode::SUCCESS,
        Ok(Outcome::LocalOnly) => ExitCode::from(1),
        Err(err) => {
            report_error(&err);
            ExitCode::from(2)
        }
    }
}

/// Something stopped drift from finishing a check.
#[derive(Debug, thiserror::Error)]
enum AppError {
    #[error("HOME is not set")]
    NoHome,

    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error("the system clock is before 1970")]
    Clock,

    #[error("could not write the report")]
    Write(#[source] io::Error),

    #[error("could not write JSON")]
    Json(#[source] serde_json::Error),

    #[error(transparent)]
    Check(#[from] CheckError),
}

/// Runs every check in turn. The exit code is the highest of the checks';
/// with `--json`, the output is an array with one envelope per check.
/// Only `repos` exists so far.
fn run_all(cli: &Cli) -> Result<Outcome, AppError> {
    let settings = repos_settings(cli)?;
    let reports = repos(&settings, &[])?;
    if cli.json {
        print_json(&[json::repos(&reports)])?;
    } else {
        print_tree(&reports, &settings)?;
    }
    Ok(outcome(&reports))
}

/// `drift repos`: one envelope with `--json`, otherwise the tree.
fn run_repos(cli: &Cli, filters: &[Pattern]) -> Result<Outcome, AppError> {
    let settings = repos_settings(cli)?;
    let reports = repos(&settings, filters)?;
    if cli.json {
        print_json(&json::repos(&reports))?;
    } else {
        print_tree(&reports, &settings)?;
    }
    Ok(outcome(&reports))
}

/// The `[repos]` settings from the config file, or the defaults.
fn repos_settings(cli: &Cli) -> Result<ReposSettings, AppError> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .ok_or(AppError::NoHome)?;
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let location = config::locate(cli.config.as_deref(), xdg.as_deref(), &home);
    Ok(config::load(&location, &home)?)
}

fn repos(settings: &ReposSettings, filters: &[Pattern]) -> Result<Vec<RepoReport>, AppError> {
    Ok(check(
        &GitCli::new(),
        &settings.roots,
        filters,
        &settings.exclude,
        settings.workers,
    )?)
}

fn outcome(reports: &[RepoReport]) -> Outcome {
    if reports.iter().any(RepoReport::has_local_only_work) {
        Outcome::LocalOnly
    } else {
        Outcome::Clear
    }
}

fn print_tree(reports: &[RepoReport], settings: &ReposSettings) -> Result<(), AppError> {
    let options = RenderOptions {
        now: now()?,
        max_listed: settings.max_listed,
    };
    print(&render(reports, &options))
}

fn print_json(value: &impl Serialize) -> Result<(), AppError> {
    let mut text = serde_json::to_string_pretty(value).map_err(AppError::Json)?;
    text.push('\n');
    print(&text)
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

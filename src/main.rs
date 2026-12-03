//! drift: show how this machine has drifted from its git remotes and the
//! dotfiles repo.

use std::error::Error;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use anstream::ColorChoice;
use clap::{Args, Parser, Subcommand, ValueEnum};
use drift::adopt::{self, AdoptError};
use drift::config::{self, ConfigError, DotfilesSettings, Settings, SoftwareSettings};
use drift::dotfiles::{self, DotfilesError, DotfilesReport};
use drift::filter::Pattern;
use drift::git::GitCli;
use drift::json;
use drift::list_output::{render_dotfiles, render_software};
use drift::output::{RenderOptions, header, render};
use drift::repos::{CheckError, check};
use drift::software::{self, SoftwareError, SoftwareReport, SystemRunner};
use drift::status::RepoReport;
use serde::Serialize;

const EXIT_CODES: &str = "\
Exit codes:
  0  nothing exists only on this machine
  1  local-only work found
  2  error";

const ADOPT_EXIT_CODES: &str = "\
Exit codes:
  0  everything named was adopted (or already was)
  1  something was skipped, or the answer was no
  2  error";

/// Show how this machine has drifted from its git remotes and the dotfiles
/// repo.
///
/// With no subcommand, drift runs every check.
#[derive(Debug, Parser)]
#[command(version, about, after_help = EXIT_CODES)]
struct Cli {
    /// Print JSON instead of text.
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

    /// Compare the dotfiles repo's home/ folder with ~, both ways.
    #[command(after_help = EXIT_CODES)]
    Dotfiles(DotfilesArgs),

    /// Compare the Brewfile with installed packages: untracked, missing, and
    /// outdated.
    #[command(after_help = EXIT_CODES)]
    Software,
}

#[derive(Debug, Args)]
struct DotfilesArgs {
    #[command(subcommand)]
    command: Option<DotfilesCommand>,
}

#[derive(Debug, Subcommand)]
enum DotfilesCommand {
    /// Move files from ~ into the dotfiles repo's home/ folder and link
    /// them back. Shows what it will move and asks first.
    #[command(after_help = ADOPT_EXIT_CODES)]
    Adopt(AdoptArgs),
}

#[derive(Debug, Args)]
struct AdoptArgs {
    /// Files or folders under ~. A folder is adopted file by file and
    /// stays a real folder.
    #[arg(value_name = "PATH", required = true)]
    paths: Vec<PathBuf>,
}

#[derive(Debug, Args)]
struct ReposArgs {
    /// Only check these: an owner, a repo name (any owner), or owner/repo.
    #[arg(value_name = "FILTER", value_parser = Pattern::parse)]
    filters: Vec<Pattern>,
}

/// What a run found. Ordered so the highest one decides the exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Clear,
    LocalOnly,
    /// `adopt` skipped something or was cancelled.
    Incomplete,
    /// A check failed after others had printed (bare `drift` only).
    Failed,
}

impl Outcome {
    fn from_local_only(local_only: bool) -> Self {
        if local_only {
            Self::LocalOnly
        } else {
            Self::Clear
        }
    }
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
        Some(Command::Dotfiles(DotfilesArgs {
            command: Some(DotfilesCommand::Adopt(args)),
        })) => run_adopt(&cli, &args.paths),
        Some(Command::Dotfiles(_)) => run_dotfiles(&cli),
        Some(Command::Software) => run_software(&cli),
        None => run_all(&cli),
    };
    match result {
        Ok(Outcome::Clear) => ExitCode::SUCCESS,
        Ok(Outcome::LocalOnly | Outcome::Incomplete) => ExitCode::from(1),
        Ok(Outcome::Failed) => ExitCode::from(2),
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

    #[error(transparent)]
    Dotfiles(#[from] DotfilesError),

    #[error(transparent)]
    Software(#[from] SoftwareError),

    #[error("drift dotfiles adopt has no JSON output")]
    AdoptJson,

    #[error("could not read the current folder")]
    Cwd(#[source] io::Error),

    #[error(transparent)]
    Adopt(#[from] AdoptError),
}

/// Any check's envelope, so bare `drift --json` can print them in one
/// array.
#[derive(Debug, Serialize)]
#[serde(untagged)]
enum AnyEnvelope<'a> {
    Repos(json::Envelope<Vec<json::Repo<'a>>>),
    Dotfiles(json::Envelope<json::Dotfiles<'a>>),
    Software(json::Envelope<json::Software<'a>>),
}

/// Runs every check at once and prints them in a fixed order, each under
/// a `[name]` header. A failed check prints its error and the others still
/// print. The exit code is the highest of the checks'; with `--json`, the
/// output is an array with one envelope per check that finished.
fn run_all(cli: &Cli) -> Result<Outcome, AppError> {
    let (settings, home) = settings(cli)?;
    let now = now()?;

    let (repos, dotfiles, software) = thread::scope(|scope| {
        let repos = scope.spawn(|| repos(&settings, &[]));
        let dotfiles = scope.spawn(|| check_dotfiles(&settings.dotfiles, &home));
        let software = scope.spawn(|| check_software(&settings));
        (join(repos), join(dotfiles), join(software))
    });

    let mut outcome = Outcome::Clear;
    let mut envelopes = Vec::new();
    let mut sections: Vec<(&str, String)> = Vec::new();
    let mut errors: Vec<&AppError> = Vec::new();

    match &repos {
        Ok(reports) => {
            let found = reports.iter().any(RepoReport::has_local_only_work);
            outcome = outcome.max(Outcome::from_local_only(found));
            envelopes.push(AnyEnvelope::Repos(json::repos(reports)));
            sections.push(("repos", repos_text(reports, &settings, now)));
        }
        Err(err) => errors.push(err),
    }
    match &dotfiles {
        Ok(report) => {
            outcome = outcome.max(Outcome::from_local_only(report.has_local_only_work()));
            envelopes.push(AnyEnvelope::Dotfiles(json::dotfiles(report)));
            sections.push(("dotfiles", render_dotfiles(report)));
        }
        Err(err) => errors.push(err),
    }
    match &software {
        Ok(report) => {
            outcome = outcome.max(Outcome::from_local_only(report.has_local_only_work()));
            envelopes.push(AnyEnvelope::Software(json::software(report)));
            sections.push(("software", render_software(report)));
        }
        Err(err) => errors.push(err),
    }

    if cli.json {
        print_json(&envelopes)?;
    } else {
        let text = sections
            .iter()
            .map(|(name, text)| header(name) + text)
            .collect::<Vec<_>>()
            .join("\n");
        print(&text)?;
    }
    // Errors go to stderr, after the checks that finished.
    for err in &errors {
        report_error(*err);
    }
    if !errors.is_empty() {
        outcome = Outcome::Failed;
    }
    Ok(outcome)
}

/// A finished thread's result. drift's code doesn't panic, so a panic here
/// is passed on as it is.
fn join<T>(handle: thread::ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

/// `drift repos`: one envelope with `--json`, otherwise the tree.
fn run_repos(cli: &Cli, filters: &[Pattern]) -> Result<Outcome, AppError> {
    let (settings, _) = settings(cli)?;
    let reports = repos(&settings, filters)?;
    if cli.json {
        print_json(&json::repos(&reports))?;
    } else {
        print(&repos_text(&reports, &settings, now()?))?;
    }
    Ok(Outcome::from_local_only(
        reports.iter().any(RepoReport::has_local_only_work),
    ))
}

/// `drift dotfiles`.
fn run_dotfiles(cli: &Cli) -> Result<Outcome, AppError> {
    let (settings, home) = settings(cli)?;
    let report = check_dotfiles(&settings.dotfiles, &home)?;
    if cli.json {
        print_json(&json::dotfiles(&report))?;
    } else {
        print(&render_dotfiles(&report))?;
    }
    Ok(Outcome::from_local_only(report.has_local_only_work()))
}

/// `drift dotfiles adopt`: shows the plan, asks, then moves and links.
/// Skipped paths go to stderr.
fn run_adopt(cli: &Cli, paths: &[PathBuf]) -> Result<Outcome, AppError> {
    if cli.json {
        return Err(AppError::AdoptJson);
    }
    let (settings, home) = settings(cli)?;
    let DotfilesSettings { repo, ignore_file } = &settings.dotfiles;
    let cwd = std::env::current_dir().map_err(AppError::Cwd)?;
    let plan = adopt::plan(paths, &cwd, &home, repo, ignore_file)?;

    for skip in &plan.skipped {
        anstream::eprintln!("skip: {}", adopt::describe(skip, &home));
    }
    let outcome = if plan.skipped.is_empty() {
        Outcome::Clear
    } else {
        Outcome::Incomplete
    };
    if plan.files.is_empty() {
        print("Nothing to adopt.\n")?;
        return Ok(outcome);
    }

    let count = plan.files.len();
    print(&adopt::render_plan(&plan.files, &home, repo))?;
    print(&format!("Adopt {count} file(s)? [y/N] "))?;
    if !confirmed() {
        print("Cancelled.\n")?;
        return Ok(Outcome::Incomplete);
    }
    adopt::apply(&plan.files, &home, repo)?;
    print(&format!("Adopted {count} file(s).\n"))?;
    Ok(outcome)
}

/// True when stdin's next line is `y` or `yes`. No answer is a no.
fn confirmed() -> bool {
    let mut answer = String::new();
    // A failed read is no answer.
    let _ = io::stdin().read_line(&mut answer);
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// `drift software`.
fn run_software(cli: &Cli) -> Result<Outcome, AppError> {
    let (settings, _) = settings(cli)?;
    let report = check_software(&settings)?;
    if cli.json {
        print_json(&json::software(&report))?;
    } else {
        print(&render_software(&report))?;
    }
    Ok(Outcome::from_local_only(report.has_local_only_work()))
}

/// The settings from the config file (or the defaults), and the home
/// folder.
fn settings(cli: &Cli) -> Result<(Settings, PathBuf), AppError> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .ok_or(AppError::NoHome)?;
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let location = config::locate(cli.config.as_deref(), xdg.as_deref(), &home);
    let settings = config::load(&location, &home)?;
    Ok((settings, home))
}

fn repos(settings: &Settings, filters: &[Pattern]) -> Result<Vec<RepoReport>, AppError> {
    let repos = &settings.repos;
    Ok(check(
        &GitCli::new(),
        &repos.roots,
        filters,
        &repos.exclude,
        settings.concurrency,
    )?)
}

fn check_dotfiles(settings: &DotfilesSettings, home: &Path) -> Result<DotfilesReport, AppError> {
    Ok(dotfiles::check(
        &settings.repo,
        home,
        &settings.ignore_file,
    )?)
}

fn check_software(settings: &Settings) -> Result<SoftwareReport, AppError> {
    let SoftwareSettings {
        brewfile,
        apps_ignore,
        app_dirs,
    } = &settings.software;
    Ok(software::check(
        &SystemRunner,
        brewfile,
        apps_ignore,
        app_dirs,
        settings.concurrency,
    )?)
}

fn repos_text(reports: &[RepoReport], settings: &Settings, now: i64) -> String {
    let options = RenderOptions {
        now,
        max_listed: settings.repos.max_listed,
    };
    render(reports, &options)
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

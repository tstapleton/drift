//! The `software` check: compares the Brewfile with what's installed, both
//! ways, and lists apps that nothing accounts for.
//!
//! - Brew: Brewfile formulae and casks that aren't installed (not applied),
//!   and formulae installed on request or casks that the Brewfile doesn't
//!   list (not tracked).
//! - Apps: `.app` bundles in the app folders that no Brewfile cask or
//!   Brewfile `mas` entry covers, and that drift's `apps.ignore` doesn't list
//!   (not tracked). Apple's own apps are skipped.
//! - Outdated: Brewfile packages with a newer version (see
//!   [`crate::outdated`]).
//!
//! Every outside command goes through [`Runner`]. Every one of them only
//! reads, apart from `brew update`, which refreshes brew's index.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use globset::GlobSet;

use crate::lines::{IgnoreFileError, read_globs};
use crate::outdated::{self, Outdated};
use crate::pool::parallel_map;

/// What the `software` check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoftwareReport {
    pub brewfile: PathBuf,
    /// Installed, not in the repo. Everything here is local-only.
    pub not_tracked: NotTracked,
    /// In the Brewfile, not installed.
    pub not_applied: NotApplied,
    /// In the Brewfile, with a newer version.
    pub outdated: Outdated,
    /// brew's reason when `brew update` failed; outdated then uses brew's
    /// cached index.
    pub update_error: Option<String>,
}

impl SoftwareReport {
    /// True when something is installed that the repo doesn't track.
    #[must_use]
    pub fn has_local_only_work(&self) -> bool {
        let n = &self.not_tracked;
        !(n.formulae.is_empty() && n.casks.is_empty() && n.apps.is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotTracked {
    /// Formulae installed on request (not as dependencies), as brew names
    /// them.
    pub formulae: Vec<String>,
    pub casks: Vec<String>,
    /// Sorted by folder, then name.
    pub apps: Vec<App>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotApplied {
    /// As the Brewfile names them.
    pub formulae: Vec<String>,
    pub casks: Vec<String>,
}

/// An `.app` bundle that the repo doesn't cover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub path: PathBuf,
    /// Installed from the App Store, but not in the Brewfile's `mas` lines.
    pub app_store: bool,
}

impl App {
    /// The bundle's file name, such as `Things3.app`.
    #[must_use]
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map_or_default(|name| name.to_string_lossy().into_owned())
    }
}

/// A command's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs outside commands. A trait so tests can fake them.
pub trait Runner: Sync {
    /// Runs `program` with `args` and returns its output.
    ///
    /// # Errors
    ///
    /// Fails when the program can't be started or prints non-UTF-8.
    fn run(&self, program: &str, args: &[&OsStr]) -> Result<Output, SoftwareError>;
}

/// Runs the real commands, with stdin closed and brew's auto-update and
/// hints turned off.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&self, program: &str, args: &[&OsStr]) -> Result<Output, SoftwareError> {
        let output = Command::new(program)
            .args(args)
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_ENV_HINTS", "1")
            .stdin(Stdio::null())
            .output()
            .map_err(|source| SoftwareError::Spawn {
                program: program.to_owned(),
                source,
            })?;
        let text = |bytes: Vec<u8>| {
            String::from_utf8(bytes).map_err(|_| SoftwareError::NotUtf8 {
                command: command_line(program, args),
            })
        };
        Ok(Output {
            success: output.status.success(),
            stdout: text(output.stdout)?,
            stderr: text(output.stderr)?,
        })
    }
}

/// The `software` check couldn't finish.
#[derive(Debug, thiserror::Error)]
pub enum SoftwareError {
    #[error("could not run {program}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },

    #[error("`{command}` failed: {stderr}")]
    Failed { command: String, stderr: String },

    #[error("`{command}` printed output that isn't UTF-8")]
    NotUtf8 { command: String },

    #[error("could not parse the output of `{command}`")]
    BadOutput {
        command: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("could not read {}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error(transparent)]
    Ignore(#[from] IgnoreFileError),
}

/// Compares `brewfile` with what brew has installed, lists the apps in
/// `app_dirs` that the Brewfile doesn't cover and `apps_ignore` (globs
/// matched against the `.app` name) doesn't list, and lists Brewfile
/// packages with a newer version. Changes nothing but brew's index.
///
/// # Errors
///
/// Fails when the Brewfile is missing, brew can't be run, a brew
/// command other than `brew update` fails, or a file or app folder can't be
/// read.
pub fn check(
    runner: &impl Runner,
    brewfile: &Path,
    apps_ignore: &Path,
    app_dirs: &[PathBuf],
    workers: usize,
) -> Result<SoftwareReport, SoftwareError> {
    let brewfile_text = std::fs::read_to_string(brewfile).map_err(|source| SoftwareError::Io {
        path: brewfile.to_path_buf(),
        source,
    })?;
    let ignored = read_globs(apps_ignore)?;

    // Before anything else asks brew about versions.
    let update_error = outdated::update(runner)?;
    let brew = brew_state(runner, brewfile)?;
    let untracked_casks = missing_from(&brew.installed_casks, &brew.brewfile_casks);
    // Apps from untracked casks count as covered too: they're already
    // listed as the cask.
    let all_casks: Vec<String> = brew
        .brewfile_casks
        .iter()
        .chain(&untracked_casks)
        .cloned()
        .collect();
    let covered = Covered {
        cask_apps: cask_apps(runner, &all_casks)?,
        mas: brewfile_mas(&brewfile_text),
        ignored,
    };
    let apps = untracked_apps(runner, app_dirs, &covered, workers)?;
    let outdated = outdated::check(runner, &brew.brewfile_formulae, &brew.brewfile_casks)?;

    Ok(SoftwareReport {
        brewfile: brewfile.to_path_buf(),
        not_tracked: NotTracked {
            formulae: missing_from(&brew.leaves, &brew.brewfile_formulae),
            casks: untracked_casks,
            apps,
        },
        not_applied: NotApplied {
            formulae: missing_from(&brew.brewfile_formulae, &brew.installed_formulae),
            casks: missing_from(&brew.brewfile_casks, &brew.installed_casks),
        },
        outdated,
        update_error,
    })
}

/// What brew and the Brewfile say, one list per command.
struct BrewState {
    brewfile_formulae: Vec<String>,
    brewfile_casks: Vec<String>,
    installed_formulae: Vec<String>,
    installed_casks: Vec<String>,
    /// Formulae installed on purpose, not as dependencies.
    leaves: Vec<String>,
}

/// Runs the brew commands at the same time; each one takes a while.
fn brew_state(runner: &impl Runner, brewfile: &Path) -> Result<BrewState, SoftwareError> {
    let file = brewfile.as_os_str();
    let commands: [&[&OsStr]; 5] = [
        &[
            "bundle".as_ref(),
            "list".as_ref(),
            "--formula".as_ref(),
            "--file".as_ref(),
            file,
        ],
        &[
            "bundle".as_ref(),
            "list".as_ref(),
            "--cask".as_ref(),
            "--file".as_ref(),
            file,
        ],
        &["list".as_ref(), "--formula".as_ref()],
        &["list".as_ref(), "--cask".as_ref()],
        &["leaves".as_ref(), "--installed-on-request".as_ref()],
    ];
    let mut results =
        parallel_map(&commands, commands.len(), |args| brew_lines(runner, args)).into_iter();
    let mut next = || results.next().unwrap_or_else(|| Ok(Vec::new()));
    Ok(BrewState {
        brewfile_formulae: next()?,
        brewfile_casks: next()?,
        installed_formulae: next()?,
        installed_casks: next()?,
        leaves: next()?,
    })
}

/// Runs brew and returns its output lines, trimmed and non-empty.
fn brew_lines(runner: &impl Runner, args: &[&OsStr]) -> Result<Vec<String>, SoftwareError> {
    Ok(output_lines(&brew(runner, args)?))
}

/// Runs brew; a non-zero exit is an error.
pub(crate) fn brew(runner: &impl Runner, args: &[&OsStr]) -> Result<String, SoftwareError> {
    let output = runner.run("brew", args)?;
    if output.success {
        Ok(output.stdout)
    } else {
        Err(SoftwareError::Failed {
            command: command_line("brew", args),
            stderr: output.stderr.trim().to_owned(),
        })
    }
}

fn output_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The `.app` names that `casks` install.
fn cask_apps(runner: &impl Runner, casks: &[String]) -> Result<HashSet<String>, SoftwareError> {
    if casks.is_empty() {
        return Ok(HashSet::new());
    }
    let mut args: Vec<&OsStr> = vec!["info".as_ref(), "--cask".as_ref(), "--json=v2".as_ref()];
    args.extend(casks.iter().map(OsStr::new));
    let json = brew(runner, &args)?;
    parse_cask_apps(&json).map_err(|source| SoftwareError::BadOutput {
        command: "brew info --cask --json=v2".to_owned(),
        source,
    })
}

/// Reads `brew info --cask --json=v2`: each cask has a list of artifacts,
/// and an `app` artifact lists the bundles it installs, each a name or an
/// object with a `target` name.
fn parse_cask_apps(json: &str) -> Result<HashSet<String>, serde_json::Error> {
    #[derive(serde::Deserialize)]
    struct Info {
        #[serde(default)]
        casks: Vec<Cask>,
    }
    #[derive(serde::Deserialize)]
    struct Cask {
        #[serde(default)]
        artifacts: Vec<serde_json::Value>,
    }

    let info: Info = serde_json::from_str(json)?;
    let names = info
        .casks
        .iter()
        .flat_map(|cask| &cask.artifacts)
        .filter_map(|artifact| artifact.get("app")?.as_array())
        .flatten()
        .filter_map(|app| {
            app.as_str()
                .or_else(|| app.get("target")?.as_str())
                .and_then(|name| Path::new(name).file_name())
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    Ok(names)
}

/// The Brewfile's `mas` entries, such as `mas "Things", id: 904280696`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Mas {
    /// App Store IDs.
    ids: HashSet<String>,
    /// Names, squashed (see [`squash`]), for apps Spotlight has no ID for.
    names: HashSet<String>,
}

fn brewfile_mas(brewfile: &str) -> Mas {
    let mut mas = Mas::default();
    for line in crate::lines::lines(brewfile) {
        let Some(rest) = line.strip_prefix("mas") else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let mut quoted = rest.split('"');
        if let Some(name) = quoted.nth(1) {
            mas.names.insert(squash(name));
        }
        if let Some((_, after)) = rest.split_once("id:") {
            let id: String = after
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if !id.is_empty() {
                mas.ids.insert(id);
            }
        }
    }
    mas
}

/// For loose name matching, such as `Things 3` and `Things3.app`: no
/// `.app`, lowercase, letters and digits only.
fn squash(name: &str) -> String {
    name.strip_suffix(".app")
        .unwrap_or(name)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// `oven-sh/bun/bun` and `bun` are the same formula.
pub(crate) fn short_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The entries of `wanted` that `have` doesn't have, comparing short names.
fn missing_from(wanted: &[String], have: &[String]) -> Vec<String> {
    let have: HashSet<&str> = have.iter().map(|name| short_name(name)).collect();
    wanted
        .iter()
        .filter(|name| !have.contains(short_name(name)))
        .cloned()
        .collect()
}

/// What accounts for an app: the Brewfile, or `apps.ignore`.
struct Covered {
    cask_apps: HashSet<String>,
    mas: Mas,
    ignored: GlobSet,
}

/// The `.app` bundles directly in `app_dirs` that the repo doesn't cover.
/// A missing folder has no apps.
fn untracked_apps(
    runner: &impl Runner,
    app_dirs: &[PathBuf],
    covered: &Covered,
    workers: usize,
) -> Result<Vec<App>, SoftwareError> {
    let mut paths = Vec::new();
    for dir in app_dirs {
        paths.extend(app_bundles(dir)?);
    }
    let apps = parallel_map(&paths, workers, |path| untracked_app(runner, path, covered));
    Ok(apps
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect())
}

/// `.app` bundles directly in `dir`, sorted.
fn app_bundles(dir: &Path) -> Result<Vec<PathBuf>, SoftwareError> {
    let io_error = |source| SoftwareError::Io {
        path: dir.to_path_buf(),
        source,
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(io_error(err)),
    };
    let mut apps = Vec::new();
    for entry in entries {
        let path = entry.map_err(io_error)?.path();
        if path.extension() == Some(OsStr::new("app")) {
            apps.push(path);
        }
    }
    apps.sort();
    Ok(apps)
}

/// The app, when nothing covers it and it isn't Apple's.
fn untracked_app(
    runner: &impl Runner,
    path: &Path,
    covered: &Covered,
) -> Result<Option<App>, SoftwareError> {
    let name = path
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
    if covered.cask_apps.contains(&name) || covered.ignored.is_match(&name) {
        return Ok(None);
    }
    // Apple's own apps come with macOS.
    if bundle_id(runner, path)?.is_some_and(|id| id.starts_with("com.apple.")) {
        return Ok(None);
    }
    let app_store = path.join("Contents").join("_MASReceipt").exists();
    if app_store
        && let Some(id) = app_store_id(runner, path)?
        && covered.mas.ids.contains(&id)
    {
        return Ok(None);
    }
    // Fallback when Spotlight has no ID. Names can differ, such as
    // `Things 3` and `Things3.app`.
    if covered.mas.names.contains(&squash(&name)) {
        return Ok(None);
    }
    Ok(Some(App {
        path: path.to_path_buf(),
        app_store,
    }))
}

/// The app's `CFBundleIdentifier`, or `None` when its `Info.plist` doesn't
/// have one.
fn bundle_id(runner: &impl Runner, app: &Path) -> Result<Option<String>, SoftwareError> {
    let plist = app.join("Contents").join("Info.plist");
    let args: [&OsStr; 6] = [
        "-extract".as_ref(),
        "CFBundleIdentifier".as_ref(),
        "raw".as_ref(),
        "-o".as_ref(),
        "-".as_ref(),
        plist.as_os_str(),
    ];
    let output = runner.run("plutil", &args)?;
    Ok(output
        .success
        .then(|| output.stdout.trim().to_owned())
        .filter(|id| !id.is_empty()))
}

/// The App Store ID macOS records for an app. It comes from Spotlight, so
/// it's `None` for apps Spotlight hasn't indexed.
fn app_store_id(runner: &impl Runner, app: &Path) -> Result<Option<String>, SoftwareError> {
    let args: [&OsStr; 4] = [
        "-raw".as_ref(),
        "-name".as_ref(),
        "kMDItemAppStoreAdamID".as_ref(),
        app.as_os_str(),
    ];
    let output = runner.run("mdls", &args)?;
    let id = output.stdout.trim();
    Ok((output.success && !id.is_empty() && id != "(null)").then(|| id.to_owned()))
}

/// A command as it would be typed, for error messages.
fn command_line(program: &str, args: &[&OsStr]) -> String {
    let mut words: Vec<OsString> = vec![program.into()];
    words.extend(args.iter().map(|arg| (*arg).to_owned()));
    words
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;

    use super::*;
    use crate::outdated::Bump;

    #[test]
    fn short_names_drop_the_tap() {
        assert_eq!(short_name("oven-sh/bun/bun"), "bun");
        assert_eq!(short_name("bun"), "bun");
    }

    #[test]
    fn missing_from_compares_short_names_and_keeps_order() {
        let wanted = ["zed".into(), "docker/tap/sbx".into(), "bat".into()];
        let have = ["sbx".into(), "jq".into()];
        assert_eq!(missing_from(&wanted, &have), ["zed", "bat"]);
    }

    #[test]
    fn squash_matches_loose_names() {
        assert_eq!(squash("Things3.app"), "things3");
        assert_eq!(squash("Things 3"), "things3");
        assert_eq!(squash("1Password for Safari"), "1passwordforsafari");
    }

    #[test]
    fn brewfile_mas_reads_names_and_ids() {
        let brewfile = "brew \"bat\"\n# mas \"Old\", id: 1\nmas \"Things\", id: 904280696\nmas \"Tot\",id:1491071483 # note\nmaster \"x\"\n";
        let mas = brewfile_mas(brewfile);
        assert_eq!(
            mas.ids,
            HashSet::from(["904280696".into(), "1491071483".into()])
        );
        assert_eq!(mas.names, HashSet::from(["things".into(), "tot".into()]));
    }

    #[test]
    fn parse_cask_apps_reads_names_and_targets() {
        let json = r#"{"formulae": [], "casks": [
            {"token": "ghostty", "artifacts": [
                {"uninstall": [{"quit": "com.mitchellh.ghostty"}]},
                {"app": ["Ghostty.app"], "target": "/Applications/Ghostty.app"}
            ]},
            {"token": "x", "artifacts": [{"app": [{"target": "Renamed.app"}, "Sub/Inner.app"]}]},
            {"token": "font-monaspace", "artifacts": [{"font": ["a.otf"]}]}
        ]}"#;
        assert_eq!(
            parse_cask_apps(json).unwrap(),
            HashSet::from([
                "Ghostty.app".into(),
                "Renamed.app".into(),
                "Inner.app".into()
            ])
        );
        assert!(parse_cask_apps("not json").is_err());
    }

    /// Answers commands from a table of `program args...` lines. Unknown
    /// commands fail, like a real command with a bad argument.
    struct FakeRunner(HashMap<String, Output>);

    impl FakeRunner {
        fn new() -> Self {
            Self(HashMap::new())
        }

        fn ok(mut self, command: &str, stdout: &str) -> Self {
            self.0.insert(
                command.to_owned(),
                Output {
                    success: true,
                    stdout: stdout.to_owned(),
                    stderr: String::new(),
                },
            );
            self
        }
    }

    impl Runner for FakeRunner {
        fn run(&self, program: &str, args: &[&OsStr]) -> Result<Output, SoftwareError> {
            let command = command_line(program, args);
            Ok(self.0.get(&command).cloned().unwrap_or(Output {
                success: false,
                stdout: String::new(),
                stderr: format!("unexpected: {command}"),
            }))
        }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        repo: PathBuf,
        apps: PathBuf,
    }

    impl Setup {
        fn new(brewfile: &str, apps_ignore: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let repo = dir.path().join("repo");
            let apps = dir.path().join("Applications");
            fs::create_dir_all(&repo).unwrap();
            fs::create_dir_all(&apps).unwrap();
            fs::write(repo.join("Brewfile"), brewfile).unwrap();
            fs::write(dir.path().join("apps.ignore"), apps_ignore).unwrap();
            Self {
                _dir: dir,
                repo,
                apps,
            }
        }

        fn check(
            &self,
            runner: &FakeRunner,
            app_dirs: &[PathBuf],
        ) -> Result<SoftwareReport, SoftwareError> {
            let ignore = self.repo.parent().unwrap().join("apps.ignore");
            check(runner, &self.repo.join("Brewfile"), &ignore, app_dirs, 4)
        }

        /// Makes `<Applications>/<name>`, from the App Store when `mas`.
        fn app(&self, name: &str, mas: bool) -> PathBuf {
            let path = self.apps.join(name);
            fs::create_dir_all(path.join("Contents")).unwrap();
            if mas {
                fs::create_dir(path.join("Contents/_MASReceipt")).unwrap();
            }
            path
        }

        fn brewfile(&self) -> String {
            self.repo.join("Brewfile").display().to_string()
        }
    }

    /// brew answers for a Brewfile with `bat`, `jq`, and casks `ghostty`
    /// and `docker/tap/sbx`, with `sbx` and `slack` installed.
    fn brew(setup: &Setup) -> FakeRunner {
        let file = setup.brewfile();
        FakeRunner::new()
            .ok(
                &format!("brew bundle list --formula --file {file}"),
                "bat\njq\n",
            )
            .ok(
                &format!("brew bundle list --cask --file {file}"),
                "ghostty\ndocker/tap/sbx\n",
            )
            .ok("brew list --formula", "bat\nlibgit2\nllm\n")
            .ok("brew list --cask", "sbx\nslack\n")
            .ok("brew leaves --installed-on-request", "bat\nllm\n")
            .ok("brew update", "")
            .ok("brew outdated --json=v2", r#"{"formulae": [], "casks": []}"#)
            .ok(
                "brew info --cask --json=v2 ghostty docker/tap/sbx slack",
                r#"{"casks": [{"artifacts": [{"app": ["Ghostty.app"]}]}, {"artifacts": []}, {"artifacts": [{"app": ["Slack.app"]}]}]}"#,
            )
    }

    #[test]
    fn compares_brew_both_ways() {
        let setup = Setup::new("", "");

        let report = setup.check(&brew(&setup), &[]).unwrap();

        assert_eq!(
            report.not_tracked,
            NotTracked {
                formulae: vec!["llm".into()],
                casks: vec!["slack".into()],
                apps: vec![],
            }
        );
        assert_eq!(
            report.not_applied,
            NotApplied {
                formulae: vec!["jq".into()],
                casks: vec!["ghostty".into()],
            }
        );
        assert!(report.has_local_only_work());
    }

    #[test]
    fn apps_are_covered_by_casks_mas_ids_mas_names_or_apps_ignore() {
        let setup = Setup::new(
            "mas \"Things\", id: 904280696\nmas \"Tot\", id: 1491071483\n",
            "# by hand\nFestivitas.app  # https://festivitas.app/\nGoogle Chrome*.app\n",
        );
        let things = setup.app("Things3.app", true);
        let tot = setup.app("Tot.app", true);
        let keynote = setup.app("Keynote.app", true);
        let other_store = setup.app("Other Store.app", true);
        setup.app("Ghostty.app", false);
        // From the slack cask, which isn't in the Brewfile: listed once, as
        // the cask.
        setup.app("Slack.app", false);
        setup.app("Festivitas.app", false);
        setup.app("Google Chrome Canary.app", false);
        let loose = setup.app("Loose.app", false);
        fs::create_dir(setup.apps.join("Utilities")).unwrap();
        let plist = |app: &Path| app.join("Contents/Info.plist").display().to_string();
        let runner = brew(&setup)
            .ok(
                &format!("mdls -raw -name kMDItemAppStoreAdamID {}", things.display()),
                "904280696",
            )
            // Spotlight hasn't indexed Tot; its name still matches.
            .ok(
                &format!("mdls -raw -name kMDItemAppStoreAdamID {}", tot.display()),
                "(null)",
            )
            .ok(
                &format!(
                    "plutil -extract CFBundleIdentifier raw -o - {}",
                    plist(&keynote)
                ),
                "com.apple.iWork.Keynote\n",
            )
            .ok(
                &format!(
                    "plutil -extract CFBundleIdentifier raw -o - {}",
                    plist(&loose)
                ),
                "com.example.loose\n",
            );
        let missing = setup.apps.join("../NoSuchFolder");

        let report = setup
            .check(&runner, &[setup.apps.clone(), missing])
            .unwrap();

        assert_eq!(
            report.not_tracked.apps,
            [
                App {
                    path: loose,
                    app_store: false
                },
                App {
                    path: other_store,
                    app_store: true
                },
            ]
        );
    }

    #[test]
    fn lists_outdated_brewfile_packages() {
        let setup = Setup::new("", "");
        let mut runner = brew(&setup)
            .ok(
                "brew outdated --json=v2",
                r#"{"formulae": [
                    {"name": "bat", "installed_versions": ["0.26.1"], "current_version": "0.27.0"},
                    {"name": "libgit2", "installed_versions": ["1.8"], "current_version": "1.9"}
                ], "casks": [
                    {"name": "docker/tap/sbx", "installed_versions": ["0.54.1"], "current_version": "1.0.0"}
                ]}"#,
            )
            .ok(
                "brew info --json=v2 --formula bat",
                r#"{"formulae": [{"name": "bat", "urls": {"stable": {"url": "https://github.com/sharkdp/bat/archive/refs/tags/v0.27.0.tar.gz"}}}]}"#,
            )
            .ok(
                "brew info --json=v2 --cask docker/tap/sbx",
                r#"{"casks": [{"token": "sbx", "url": "https://example.com/sbx.dmg"}]}"#,
            );
        runner.0.insert(
            "brew update".into(),
            Output {
                success: false,
                stdout: String::new(),
                stderr: "Error: offline\n".into(),
            },
        );

        let report = setup.check(&runner, &[]).unwrap();

        let formulae = &report.outdated.formulae;
        assert_eq!(formulae.len(), 1, "libgit2 isn't in the Brewfile");
        assert_eq!(formulae[0].bump, Some(Bump::Minor));
        assert_eq!(
            formulae[0].releases_page.as_deref(),
            Some("https://github.com/sharkdp/bat/releases")
        );
        let casks = &report.outdated.casks;
        assert_eq!(casks[0].name, "docker/tap/sbx");
        assert_eq!(casks[0].bump, Some(Bump::Major));
        assert_eq!(casks[0].releases_page, None);
        assert_eq!(report.update_error.as_deref(), Some("offline"));
    }

    #[test]
    fn a_failed_brew_command_is_an_error() {
        let setup = Setup::new("", "");

        let err = setup.check(&FakeRunner::new(), &[]).unwrap_err();

        assert!(
            err.to_string().starts_with("`brew bundle list --formula"),
            "{err}"
        );
    }

    #[test]
    fn a_missing_brewfile_is_an_error() {
        let setup = Setup::new("", "");
        fs::remove_file(setup.repo.join("Brewfile")).unwrap();

        let err = setup.check(&brew(&setup), &[]).unwrap_err();

        assert!(err.to_string().starts_with("could not read"), "{err}");
    }
}

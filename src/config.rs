//! `~/.config/drift/config.toml`: one file, with a table per subcommand.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::filter::Pattern;
use crate::repos::DEFAULT_CONCURRENCY;

/// How many untracked files or commits the tree lists before "+N more".
pub const DEFAULT_MAX_LISTED: usize = 5;

/// Where the dotfiles repo is, unless the config says otherwise.
pub const DEFAULT_DOTFILES_REPO: &str = "~/code/tstapleton/dotfiles";

/// The Brewfile, unless the config says otherwise.
pub const DEFAULT_BREWFILE: &str = "~/code/tstapleton/dotfiles/Brewfile";

/// Globs for paths under `~` that `drift dotfiles` skips. Next to the
/// config file.
pub const HOME_IGNORE: &str = "home.ignore";

/// Globs for `.app` names that `drift software` skips. Next to the config
/// file.
pub const APPS_IGNORE: &str = "apps.ignore";

/// The config file as written. Unknown keys are errors, so typos don't pass
/// silently.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// How many repos, or apps, drift works on at once.
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub repos: ReposConfig,
    #[serde(default)]
    pub dotfiles: DotfilesConfig,
    #[serde(default)]
    pub software: SoftwareConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            repos: ReposConfig::default(),
            dotfiles: DotfilesConfig::default(),
            software: SoftwareConfig::default(),
        }
    }
}

fn default_concurrency() -> usize {
    DEFAULT_CONCURRENCY
}

/// The `[repos]` table. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReposConfig {
    pub roots: Vec<String>,
    pub exclude: Vec<String>,
    pub max_listed: usize,
}

impl Default for ReposConfig {
    fn default() -> Self {
        Self {
            roots: vec!["~/code".to_owned()],
            exclude: Vec::new(),
            max_listed: DEFAULT_MAX_LISTED,
        }
    }
}

/// The `[dotfiles]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DotfilesConfig {
    pub repo: String,
}

impl Default for DotfilesConfig {
    fn default() -> Self {
        Self {
            repo: DEFAULT_DOTFILES_REPO.to_owned(),
        }
    }
}

/// The `[software]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SoftwareConfig {
    pub brewfile: String,
    pub app_dirs: Vec<String>,
}

impl Default for SoftwareConfig {
    fn default() -> Self {
        Self {
            brewfile: DEFAULT_BREWFILE.to_owned(),
            app_dirs: vec!["/Applications".to_owned(), "~/Applications".to_owned()],
        }
    }
}

/// Every check's settings, ready to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// How many repos, or apps, to work on at once. At least 1.
    pub concurrency: usize,
    pub repos: ReposSettings,
    pub dotfiles: DotfilesSettings,
    pub software: SoftwareSettings,
}

/// The `dotfiles` settings, ready to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotfilesSettings {
    /// The dotfiles repo's working tree. Absolute, `~` expanded.
    pub repo: PathBuf,
    /// `home.ignore`, next to the config file. May not exist.
    pub ignore_file: PathBuf,
}

/// The `software` settings, ready to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoftwareSettings {
    /// Absolute, `~` expanded.
    pub brewfile: PathBuf,
    /// `apps.ignore`, next to the config file. May not exist.
    pub apps_ignore: PathBuf,
    /// Folders whose `.app` bundles are checked. Absolute, `~` expanded.
    pub app_dirs: Vec<PathBuf>,
}

/// The `repos` settings, ready to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReposSettings {
    /// Absolute paths, `~` expanded.
    pub roots: Vec<PathBuf>,
    pub exclude: Vec<Pattern>,
    pub max_listed: usize,
}

/// The config file couldn't be used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not read config file {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("invalid config file {}", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error("invalid config file {}: {message}", path.display())]
    Invalid { path: PathBuf, message: String },
}

/// Where the config file is, and whether it must exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    /// True for `--config`: a missing file is then an error. The default
    /// location may be missing, and drift uses the defaults.
    pub required: bool,
}

/// `--config` when given, else `$XDG_CONFIG_HOME/drift/config.toml` when
/// that is set to an absolute path, else `~/.config/drift/config.toml`.
#[must_use]
pub fn locate(explicit: Option<&Path>, xdg_config_home: Option<&OsStr>, home: &Path) -> Location {
    if let Some(path) = explicit {
        return Location {
            path: path.to_path_buf(),
            required: true,
        };
    }
    // The XDG spec says a relative XDG_CONFIG_HOME is invalid and ignored.
    let config_dir = xdg_config_home
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    Location {
        path: config_dir.join("drift").join("config.toml"),
        required: false,
    }
}

/// Reads the config at `location` (or the defaults, when the file is
/// optional and missing) and turns it into settings.
///
/// # Errors
///
/// Fails when the file can't be read, isn't valid TOML, has unknown keys
/// or wrong types, or has a value drift can't use.
pub fn load(location: &Location, home: &Path) -> Result<Settings, ConfigError> {
    let config = match std::fs::read_to_string(&location.path) {
        Ok(text) => parse(&text).map_err(|source| ConfigError::Parse {
            path: location.path.clone(),
            source,
        })?,
        Err(err) if err.kind() == io::ErrorKind::NotFound && !location.required => {
            Config::default()
        }
        Err(source) => {
            return Err(ConfigError::Read {
                path: location.path.clone(),
                source,
            });
        }
    };
    // The ignore files sit next to the config file, whether or not it
    // exists.
    let dir = location.path.parent().unwrap_or_else(|| Path::new(""));
    settings(&config, home, dir).map_err(|message| ConfigError::Invalid {
        path: location.path.clone(),
        message,
    })
}

fn parse(text: &str) -> Result<Config, toml::de::Error> {
    toml::from_str(text)
}

/// Checks the values and expands `~` in paths. `config_dir` holds the
/// ignore files.
fn settings(config: &Config, home: &Path, config_dir: &Path) -> Result<Settings, String> {
    if config.concurrency == 0 {
        return Err("concurrency must be at least 1".into());
    }
    Ok(Settings {
        concurrency: config.concurrency,
        repos: repos_settings(&config.repos, home)?,
        dotfiles: DotfilesSettings {
            repo: absolute("dotfiles.repo", &config.dotfiles.repo, home)?,
            ignore_file: config_dir.join(HOME_IGNORE),
        },
        software: SoftwareSettings {
            brewfile: absolute("software.brewfile", &config.software.brewfile, home)?,
            apps_ignore: config_dir.join(APPS_IGNORE),
            app_dirs: config
                .software
                .app_dirs
                .iter()
                .map(|dir| absolute("software.app_dirs entry", dir, home))
                .collect::<Result<_, _>>()?,
        },
    })
}

/// `path` with `~` expanded, or an error naming `key` when it isn't absolute.
fn absolute(key: &str, path: &str, home: &Path) -> Result<PathBuf, String> {
    let expanded = expand_home(path, home);
    if expanded.is_absolute() {
        Ok(expanded)
    } else {
        Err(format!(
            "{key} {path:?} must be an absolute path or start with ~/"
        ))
    }
}

fn repos_settings(repos: &ReposConfig, home: &Path) -> Result<ReposSettings, String> {
    if repos.roots.is_empty() {
        return Err("repos.roots is empty".into());
    }
    let roots = repos
        .roots
        .iter()
        .map(|root| absolute("repos.roots entry", root, home))
        .collect::<Result<Vec<_>, _>>()?;
    let exclude = repos
        .exclude
        .iter()
        .map(|text| Pattern::parse(text).map_err(|err| format!("repos.exclude entry: {err}")))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ReposSettings {
        roots,
        exclude,
        max_listed: repos.max_listed,
    })
}

/// Expands a leading `~` or `~/` to `home`. Nothing else is expanded.
fn expand_home(path: &str, home: &Path) -> PathBuf {
    if path == "~" {
        home.to_path_buf()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::InvalidPattern;

    const HOME: &str = "/Users/t";

    fn home() -> &'static Path {
        Path::new(HOME)
    }

    fn config_dir() -> &'static Path {
        Path::new("/Users/t/.config/drift")
    }

    #[test]
    fn locate_prefers_the_flag_then_xdg_then_home() {
        let flag = Path::new("/tmp/drift.toml");
        assert_eq!(
            locate(Some(flag), Some(OsStr::new("/xdg")), home()),
            Location {
                path: flag.into(),
                required: true
            }
        );
        assert_eq!(
            locate(None, Some(OsStr::new("/xdg")), home()),
            Location {
                path: "/xdg/drift/config.toml".into(),
                required: false
            }
        );
        assert_eq!(
            locate(None, None, home()),
            Location {
                path: "/Users/t/.config/drift/config.toml".into(),
                required: false
            }
        );
    }

    #[test]
    fn locate_ignores_an_empty_or_relative_xdg_config_home() {
        // The XDG spec says to ignore relative paths.
        let fallback = PathBuf::from("/Users/t/.config/drift/config.toml");
        assert_eq!(locate(None, Some(OsStr::new("")), home()).path, fallback);
        assert_eq!(
            locate(None, Some(OsStr::new("rel/dir")), home()).path,
            fallback
        );
    }

    #[test]
    fn expand_home_only_touches_a_leading_tilde() {
        assert_eq!(expand_home("~", home()), PathBuf::from(HOME));
        assert_eq!(
            expand_home("~/code", home()),
            PathBuf::from("/Users/t/code")
        );
        assert_eq!(expand_home("/srv/code", home()), PathBuf::from("/srv/code"));
        assert_eq!(expand_home("~bob/code", home()), PathBuf::from("~bob/code"));
        assert_eq!(expand_home("/a/~/b", home()), PathBuf::from("/a/~/b"));
    }

    #[test]
    fn empty_file_gives_the_spec_defaults() {
        let config = parse("").unwrap();
        assert_eq!(
            settings(&config, home(), config_dir()),
            Ok(Settings {
                concurrency: 8,
                repos: ReposSettings {
                    roots: vec!["/Users/t/code".into()],
                    exclude: vec![],
                    max_listed: 5,
                },
                dotfiles: DotfilesSettings {
                    repo: "/Users/t/code/tstapleton/dotfiles".into(),
                    ignore_file: "/Users/t/.config/drift/home.ignore".into(),
                },
                software: SoftwareSettings {
                    brewfile: "/Users/t/code/tstapleton/dotfiles/Brewfile".into(),
                    apps_ignore: "/Users/t/.config/drift/apps.ignore".into(),
                    app_dirs: vec!["/Applications".into(), "/Users/t/Applications".into()],
                },
            })
        );
    }

    #[test]
    fn the_spec_example_parses() {
        let text = r#"
concurrency = 8

[repos]
roots = ["~/code"]

# optional
exclude = ["someowner/archived-repo"]
max_listed = 5

[dotfiles]
repo = "~/code/tstapleton/dotfiles"

[software]
brewfile = "~/code/tstapleton/dotfiles/Brewfile"
app_dirs = ["/Applications", "~/Applications"]
"#;
        let config = parse(text).unwrap();
        let settings = settings(&config, home(), config_dir()).unwrap().repos;
        assert_eq!(settings.roots, [PathBuf::from("/Users/t/code")]);
        assert_eq!(
            settings.exclude,
            [Pattern::parse("someowner/archived-repo").unwrap()]
        );
    }

    #[test]
    fn partial_table_keeps_defaults_for_the_rest() {
        let config =
            parse("[repos]\nmax_listed = 2\nroots = [\"/srv/code\", \"~/work\"]\n").unwrap();
        let settings = settings(&config, home(), config_dir()).unwrap().repos;
        assert_eq!(settings.max_listed, 2);
        assert_eq!(
            settings.roots,
            [PathBuf::from("/srv/code"), PathBuf::from("/Users/t/work")]
        );
    }

    #[test]
    fn unknown_keys_and_wrong_types_are_errors() {
        for text in [
            "[repos]\nroot = [\"~/code\"]\n",
            "[repo]\nroots = [\"~/code\"]\n",
            "colour = true\n",
            "[repos]\nroots = \"~/code\"\n",
            "concurrency = -1\n",
            "[repos]\nfetch_concurrency = 8\n",
            "[dotfiles]\nhome = \"~\"\n",
            "[software]\napp_dirs = \"/Applications\"\n",
            "[software]\nrepo = \"~/dots\"\n",
        ] {
            assert!(parse(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn concurrency_must_be_at_least_1() {
        let config = parse("concurrency = 0\n").unwrap();
        assert_eq!(
            settings(&config, home(), config_dir()).unwrap_err(),
            "concurrency must be at least 1"
        );
    }

    #[test]
    fn unusable_values_are_errors() {
        let bad = |repos: ReposConfig| repos_settings(&repos, home()).unwrap_err();
        let defaults = ReposConfig::default;

        assert_eq!(
            bad(ReposConfig {
                roots: vec![],
                ..defaults()
            }),
            "repos.roots is empty"
        );
        assert_eq!(
            bad(ReposConfig {
                roots: vec!["code".into()],
                ..defaults()
            }),
            "repos.roots entry \"code\" must be an absolute path or start with ~/"
        );
        assert_eq!(
            bad(ReposConfig {
                exclude: vec!["a/b/c".into()],
                ..defaults()
            }),
            format!("repos.exclude entry: {}", InvalidPattern("a/b/c".into()))
        );
    }

    #[test]
    fn ignore_files_sit_next_to_the_config_file_even_when_it_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let location = Location {
            path: dir.path().join("drift.toml"),
            required: false,
        };

        let loaded = load(&location, home()).unwrap();

        assert_eq!(loaded.dotfiles.ignore_file, dir.path().join("home.ignore"));
        assert_eq!(loaded.software.apps_ignore, dir.path().join("apps.ignore"));
    }

    #[test]
    fn dotfiles_and_software_paths_expand_and_must_be_absolute() {
        let config = parse(
            "[dotfiles]\nrepo = \"/srv/dots\"\n[software]\nbrewfile = \"~/dots/Brewfile\"\napp_dirs = []\n",
        )
        .unwrap();
        let loaded = settings(&config, home(), config_dir()).unwrap();
        assert_eq!(loaded.dotfiles.repo, PathBuf::from("/srv/dots"));
        assert_eq!(
            loaded.software.brewfile,
            PathBuf::from("/Users/t/dots/Brewfile")
        );
        assert_eq!(loaded.software.app_dirs, Vec::<PathBuf>::new());

        let config = parse("[dotfiles]\nrepo = \"dots\"\n").unwrap();
        assert_eq!(
            settings(&config, home(), config_dir()).unwrap_err(),
            "dotfiles.repo \"dots\" must be an absolute path or start with ~/"
        );
        let config = parse("[software]\napp_dirs = [\"Apps\"]\n").unwrap();
        assert_eq!(
            settings(&config, home(), config_dir()).unwrap_err(),
            "software.app_dirs entry \"Apps\" must be an absolute path or start with ~/"
        );
    }
}

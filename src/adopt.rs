//! `drift dotfiles adopt`: moves files from `~` into the dotfiles repo's
//! `home/` folder and links them back. The one part of drift that changes
//! anything.
//!
//! [`plan`] only reads; [`apply`] moves and links. The CLI shows the plan
//! and asks before applying it.

use std::io;
use std::path::{Path, PathBuf};

use std::os::unix::fs::symlink;

use globset::GlobSet;

use crate::dotfiles::DotfilesError;
use crate::fs::{Kind, ReadError, canonical, kind_of, link_target, list, points_into, tilde};
use crate::lines::{IgnoreFileError, read_globs};

/// What adopting the given paths would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Files to move, relative to `~` and to `<repo>/home/`. Sorted, no
    /// duplicates.
    pub files: Vec<PathBuf>,
    /// What was left alone, in the order found.
    pub skipped: Vec<Skip>,
}

/// A path that won't be adopted. Paths are absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// Nothing at this path.
    Missing(PathBuf),
    /// Not inside `~`, or `~` itself.
    OutsideHome(PathBuf),
    /// Inside the dotfiles repo, named directly or reached through a link.
    InsideRepo(PathBuf),
    /// Matches a glob in `home.ignore`.
    Ignored(PathBuf),
    /// The repo already has a file or folder at this path.
    InRepo(PathBuf),
    /// A symlink that points outside the repo.
    LinksElsewhere { path: PathBuf, target: PathBuf },
}

/// Adopting couldn't finish.
#[derive(Debug, thiserror::Error)]
pub enum AdoptError {
    #[error(transparent)]
    Dotfiles(#[from] DotfilesError),

    #[error(transparent)]
    Read(#[from] ReadError),

    #[error(transparent)]
    Ignore(#[from] IgnoreFileError),

    #[error("could not create {}", path.display())]
    CreateDir {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("could not move {} to {}", from.display(), to.display())]
    Move {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("could not link {} to {}", link.display(), target.display())]
    Link {
        link: PathBuf,
        target: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Works out which files adopting `paths` would move. A relative path is
/// taken from `cwd`. A folder is adopted file by file; the folder itself
/// stays. Skips `.DS_Store` files, files the repo already has, paths that
/// match `ignore_file`, and symlinks that point outside the repo (ones into
/// it are already adopted). Reads only.
///
/// # Errors
///
/// Fails when the repo has no `home/` folder, a path or folder can't be
/// read, or the ignore file can't be used.
pub fn plan(
    paths: &[PathBuf],
    cwd: &Path,
    home: &Path,
    repo: &Path,
    ignore_file: &Path,
) -> Result<Plan, AdoptError> {
    let repo_home = repo.join("home");
    if kind_of(&repo_home)? != Kind::Dir {
        return Err(DotfilesError::NoHomeFolder {
            repo: repo.to_path_buf(),
        }
        .into());
    }
    let planner = Planner {
        home,
        // A path given through a symlinked folder (/var -> /private/var)
        // resolves to the real one.
        real_home: home.canonicalize().unwrap_or_else(|_| home.to_path_buf()),
        repo,
        real_repo: repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf()),
        repo_home: &repo_home,
        ignore: &read_globs(ignore_file)?,
    };
    let mut plan = Plan {
        files: Vec::new(),
        skipped: Vec::new(),
    };
    for path in paths {
        // Dropping `.` and a trailing slash, so `~/.config/zed/` is the
        // folder, not where a symlink there points.
        let path: PathBuf = cwd.join(path).components().collect();
        planner.add(&path, &mut plan)?;
    }
    plan.files.sort();
    plan.files.dedup();
    Ok(plan)
}

/// Where a path the user named is.
enum Place {
    /// Inside `~`, relative to it.
    Home(PathBuf),
    /// Inside the dotfiles repo.
    Repo,
    /// Not inside `~`, or `~` itself.
    Outside,
}

struct Planner<'a> {
    home: &'a Path,
    real_home: PathBuf,
    repo: &'a Path,
    real_repo: PathBuf,
    repo_home: &'a Path,
    ignore: &'a GlobSet,
}

impl Planner<'_> {
    /// Adds one path the user named (absolute).
    fn add(&self, path: &Path, plan: &mut Plan) -> Result<(), AdoptError> {
        match kind_of(path)? {
            Kind::Missing => {
                plan.skipped.push(Skip::Missing(path.to_path_buf()));
                return Ok(());
            }
            Kind::Symlink => return self.link(path, plan),
            Kind::File | Kind::Dir => {}
        }
        let rel = match self.relative(path)? {
            Place::Home(rel) => rel,
            Place::Repo => {
                plan.skipped.push(Skip::InsideRepo(path.to_path_buf()));
                return Ok(());
            }
            Place::Outside => {
                plan.skipped.push(Skip::OutsideHome(path.to_path_buf()));
                return Ok(());
            }
        };
        // `.cache` in home.ignore covers `~/.cache/x/y` too.
        if rel
            .ancestors()
            .any(|a| !a.as_os_str().is_empty() && self.ignore.is_match(a))
        {
            plan.skipped.push(Skip::Ignored(self.home.join(rel)));
            return Ok(());
        }
        if kind_of(path)? == Kind::Dir {
            self.folder(&rel, plan)
        } else {
            self.file(rel, plan)
        }
    }

    /// Where `path` is. Resolves the folders above it, but not `path`
    /// itself.
    fn relative(&self, path: &Path) -> Result<Place, AdoptError> {
        let resolved = match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => canonical(parent)?.join(name),
            _ => canonical(path)?,
        };
        // The repo usually sits under ~, so it's checked first.
        if [self.repo, &self.real_repo]
            .iter()
            .any(|repo| resolved.starts_with(repo))
        {
            return Ok(Place::Repo);
        }
        for home in [self.home, &self.real_home] {
            if let Ok(rel) = resolved.strip_prefix(home)
                && !rel.as_os_str().is_empty()
            {
                return Ok(Place::Home(rel.to_path_buf()));
            }
        }
        Ok(Place::Outside)
    }

    /// Adds each file in `~/<dir>`. Ignored paths and `.DS_Store` files
    /// are left alone without a message.
    fn folder(&self, dir: &Path, plan: &mut Plan) -> Result<(), AdoptError> {
        for name in list(&self.home.join(dir))? {
            if name == ".DS_Store" {
                continue;
            }
            let path = dir.join(name);
            if self.ignore.is_match(&path) {
                continue;
            }
            let at_home = self.home.join(&path);
            match kind_of(&at_home)? {
                Kind::Dir => self.folder(&path, plan)?,
                Kind::Symlink => self.link(&at_home, plan)?,
                Kind::File => self.file(path, plan)?,
                Kind::Missing => {}
            }
        }
        Ok(())
    }

    /// A symlink into the repo is already adopted; any other is skipped.
    fn link(&self, path: &Path, plan: &mut Plan) -> Result<(), AdoptError> {
        if !points_into(path, self.repo)? {
            plan.skipped.push(Skip::LinksElsewhere {
                path: path.to_path_buf(),
                target: link_target(path)?,
            });
        }
        Ok(())
    }

    /// Adds `~/<path>` unless the repo already has something there.
    fn file(&self, path: PathBuf, plan: &mut Plan) -> Result<(), AdoptError> {
        if kind_of(&self.repo_home.join(&path))? == Kind::Missing {
            plan.files.push(path);
        } else {
            plan.skipped.push(Skip::InRepo(self.home.join(path)));
        }
        Ok(())
    }
}

/// Moves each planned file into `<repo>/home/`, creating folders as
/// needed, and links it back. Stops at the first failure; files moved
/// before it stay adopted.
///
/// # Errors
///
/// Fails when a folder can't be created, a file can't be moved, or a link
/// can't be made.
pub fn apply(files: &[PathBuf], home: &Path, repo: &Path) -> Result<(), AdoptError> {
    for path in files {
        let from = home.join(path);
        let to = repo.join("home").join(path);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|source| AdoptError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        std::fs::rename(&from, &to).map_err(|source| AdoptError::Move {
            from: from.clone(),
            to: to.clone(),
            source,
        })?;
        symlink(&to, &from).map_err(|source| AdoptError::Link {
            link: from,
            target: to,
            source,
        })?;
    }
    Ok(())
}

/// What will be moved, for the user to confirm.
#[must_use]
pub fn render_plan(files: &[PathBuf], home: &Path, repo: &Path) -> String {
    let mut out = format!(
        "Move into {} and link back:\n",
        tilde(&repo.join("home"), home)
    );
    for path in files {
        out.push_str("  ");
        out.push_str(&tilde(&home.join(path), home));
        out.push('\n');
    }
    out
}

/// Why a path was skipped, as one line.
#[must_use]
pub fn describe(skip: &Skip, home: &Path) -> String {
    let t = |path: &Path| tilde(path, home);
    match skip {
        Skip::Missing(path) => format!("{} doesn't exist", t(path)),
        Skip::OutsideHome(path) => format!("{} isn't inside ~", t(path)),
        Skip::InsideRepo(path) => format!("{} is inside the dotfiles repo", t(path)),
        Skip::Ignored(path) => format!("{} is in home.ignore", t(path)),
        Skip::InRepo(path) => format!("{} is already in the repo", t(path)),
        Skip::LinksElsewhere { path, target } => {
            format!("{} is a symlink to {}", t(path), t(target))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// A temp folder with `repo/` (holding `home/`), `home/`, and
    /// `home.ignore`.
    struct Setup {
        _dir: tempfile::TempDir,
        repo: PathBuf,
        home: PathBuf,
    }

    impl Setup {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            // Resolve /var -> /private/var so paths compare as written.
            let root = dir.path().canonicalize().unwrap();
            let repo = root.join("repo");
            let home = root.join("home");
            fs::create_dir_all(repo.join("home")).unwrap();
            fs::create_dir_all(&home).unwrap();
            Self {
                _dir: dir,
                repo,
                home,
            }
        }

        fn home_file(&self, path: &str) -> PathBuf {
            write(&self.home.join(path))
        }

        fn repo_file(&self, path: &str) -> PathBuf {
            write(&self.repo.join("home").join(path))
        }

        fn ignore_file(&self) -> PathBuf {
            self.home.parent().unwrap().join("home.ignore")
        }

        /// Plans `paths`, relative ones taken from `~`.
        fn plan(&self, paths: &[&str]) -> Plan {
            let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            plan(
                &paths,
                &self.home,
                &self.home,
                &self.repo,
                &self.ignore_file(),
            )
            .unwrap()
        }
    }

    fn write(path: &Path) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
        path.to_path_buf()
    }

    fn files(plan: &Plan) -> Vec<String> {
        plan.files.iter().map(|p| p.display().to_string()).collect()
    }

    #[test]
    fn a_file_is_planned_by_its_path_under_home() {
        let s = Setup::new();
        s.home_file(".npmrc");
        s.home_file(".config/ghostty/config");

        let plan = s.plan(&[
            ".npmrc",
            &s.home.join(".config/ghostty/config").display().to_string(),
        ]);

        assert_eq!(files(&plan), [".config/ghostty/config", ".npmrc"]);
        assert_eq!(plan.skipped, []);
    }

    #[test]
    fn a_folder_is_planned_file_by_file_without_ds_store() {
        let s = Setup::new();
        s.home_file(".config/zed/settings.json");
        s.home_file(".config/zed/themes/dark.json");
        s.home_file(".config/zed/.DS_Store");

        let plan = s.plan(&[".config/zed/"]);

        assert_eq!(
            files(&plan),
            [".config/zed/settings.json", ".config/zed/themes/dark.json"]
        );
        assert_eq!(plan.skipped, []);
    }

    #[test]
    fn a_path_given_twice_is_planned_once() {
        let s = Setup::new();
        s.home_file(".config/zed/settings.json");

        let plan = s.plan(&[".config/zed", ".config/zed/settings.json"]);

        assert_eq!(files(&plan), [".config/zed/settings.json"]);
    }

    #[test]
    fn a_file_the_repo_already_has_is_skipped() {
        let s = Setup::new();
        let at_home = s.home_file(".gitconfig");
        s.repo_file(".gitconfig");
        s.home_file(".config/zed/settings.json");
        s.home_file(".config/zed/keymap.json");
        s.repo_file(".config/zed/keymap.json");

        let plan = s.plan(&[".gitconfig", ".config/zed"]);

        assert_eq!(files(&plan), [".config/zed/settings.json"]);
        assert_eq!(
            plan.skipped,
            [
                Skip::InRepo(at_home),
                Skip::InRepo(s.home.join(".config/zed/keymap.json")),
            ]
        );
    }

    #[test]
    fn links_into_the_repo_are_already_adopted_and_others_are_skipped() {
        let s = Setup::new();
        let repo_zshrc = s.repo_file(".zshrc");
        symlink(&repo_zshrc, s.home.join(".zshrc")).unwrap();
        let elsewhere = s.home_file("old/vimrc");
        symlink(&elsewhere, s.home.join(".vimrc")).unwrap();
        s.home_file(".config/zed/settings.json");
        let repo_keymap = s.repo_file(".config/zed/keymap.json");
        symlink(&repo_keymap, s.home.join(".config/zed/keymap.json")).unwrap();
        symlink(&elsewhere, s.home.join(".config/zed/vimrc")).unwrap();

        let plan = s.plan(&[".zshrc", ".vimrc", ".config/zed"]);

        assert_eq!(files(&plan), [".config/zed/settings.json"]);
        assert_eq!(
            plan.skipped,
            [
                Skip::LinksElsewhere {
                    path: s.home.join(".vimrc"),
                    target: elsewhere.clone(),
                },
                Skip::LinksElsewhere {
                    path: s.home.join(".config/zed/vimrc"),
                    target: elsewhere,
                },
            ]
        );
    }

    #[test]
    fn missing_paths_and_paths_outside_home_are_skipped() {
        let s = Setup::new();
        let outside = write(&s.home.parent().unwrap().join("elsewhere.txt"));

        let plan = s.plan(&[".nope", &outside.display().to_string(), "."]);

        assert_eq!(files(&plan), Vec::<String>::new());
        assert_eq!(
            plan.skipped,
            [
                Skip::Missing(s.home.join(".nope")),
                Skip::OutsideHome(outside),
                Skip::OutsideHome(s.home.clone()),
            ]
        );
    }

    #[test]
    fn paths_inside_the_repo_are_skipped_even_through_a_link() {
        let s = Setup::new();
        let in_repo = s.repo_file(".zshrc");
        s.repo_file(".config/git/config");
        fs::create_dir_all(s.home.join(".config")).unwrap();
        symlink(s.repo.join("home/.config/git"), s.home.join(".config/git")).unwrap();

        let plan = s.plan(&[&in_repo.display().to_string(), ".config/git/config"]);

        assert_eq!(files(&plan), Vec::<String>::new());
        assert_eq!(
            plan.skipped,
            [
                Skip::InsideRepo(in_repo),
                Skip::InsideRepo(s.home.join(".config/git/config")),
            ]
        );
    }

    #[test]
    fn ignored_paths_are_skipped_when_named_and_left_alone_inside_a_folder() {
        let s = Setup::new();
        fs::write(s.ignore_file(), ".codex/*.json\n.cache\n").unwrap();
        s.home_file(".codex/config.toml");
        s.home_file(".codex/auth.json");
        s.home_file(".cache/x/y");

        let plan = s.plan(&[".codex", ".codex/auth.json", ".cache/x/y"]);

        assert_eq!(files(&plan), [".codex/config.toml"]);
        assert_eq!(
            plan.skipped,
            [
                Skip::Ignored(s.home.join(".codex/auth.json")),
                Skip::Ignored(s.home.join(".cache/x/y")),
            ]
        );
    }

    #[test]
    fn a_repo_without_home_is_an_error() {
        let s = Setup::new();
        fs::remove_dir(s.repo.join("home")).unwrap();
        s.home_file(".npmrc");

        let err = plan(
            &[PathBuf::from(".npmrc")],
            &s.home,
            &s.home,
            &s.repo,
            &s.ignore_file(),
        )
        .unwrap_err();

        assert!(err.to_string().ends_with("has no home/ folder"), "{err}");
    }

    #[test]
    fn apply_moves_each_file_into_the_repo_and_links_it_back() {
        let s = Setup::new();
        s.home_file(".npmrc");
        s.home_file(".config/zed/settings.json");
        let plan = s.plan(&[".npmrc", ".config/zed"]);

        apply(&plan.files, &s.home, &s.repo).unwrap();

        for path in [".npmrc", ".config/zed/settings.json"] {
            let in_repo = s.repo.join("home").join(path);
            assert_eq!(fs::read_to_string(&in_repo).unwrap(), "x");
            assert_eq!(fs::read_link(s.home.join(path)).unwrap(), in_repo);
        }
        assert!(s.home.join(".config/zed").is_dir());
    }

    #[test]
    fn the_plan_lists_each_file_under_home() {
        let home = Path::new("/Users/me");
        let repo = Path::new("/Users/me/code/me/dotfiles");
        let files = [
            PathBuf::from(".npmrc"),
            PathBuf::from(".config/zed/settings.json"),
        ];

        insta::assert_snapshot!(render_plan(&files, home, repo), @r"
        Move into ~/code/me/dotfiles/home and link back:
          ~/.npmrc
          ~/.config/zed/settings.json
        ");
    }

    #[test]
    fn each_skip_is_one_line_with_paths_under_home_shortened() {
        let home = Path::new("/Users/me");
        let skips = [
            Skip::Missing(home.join(".nope")),
            Skip::OutsideHome(PathBuf::from("/etc/hosts")),
            Skip::InsideRepo(home.join("code/me/dotfiles/README.md")),
            Skip::Ignored(home.join(".cache/x")),
            Skip::InRepo(home.join(".gitconfig")),
            Skip::LinksElsewhere {
                path: home.join(".vimrc"),
                target: PathBuf::from("/opt/vim/vimrc"),
            },
        ];

        let lines: Vec<String> = skips.iter().map(|skip| describe(skip, home)).collect();

        assert_eq!(
            lines,
            [
                "~/.nope doesn't exist",
                "/etc/hosts isn't inside ~",
                "~/code/me/dotfiles/README.md is inside the dotfiles repo",
                "~/.cache/x is in home.ignore",
                "~/.gitconfig is already in the repo",
                "~/.vimrc is a symlink to /opt/vim/vimrc",
            ]
        );
    }
}

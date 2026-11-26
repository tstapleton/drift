//! The `dotfiles` check: compares the dotfiles repo's `home/` folder with
//! `~`, both ways.
//!
//! Each file in `<repo>/home/` should be a symlink at the same path under
//! `~`. Dotfiles under `~` that the repo doesn't have, and that
//! `<repo>/home-ignore.txt` doesn't list, exist only on this machine.

use std::io;
use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

use crate::lines::read_lines;

/// What the `dotfiles` check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotfilesReport {
    /// The dotfiles repo's working tree.
    pub repo: PathBuf,
    /// The home folder that was compared with `<repo>/home/`.
    pub home: PathBuf,
    /// On this machine, not in the repo. Sorted by path. Everything here is
    /// local-only.
    pub not_tracked: Vec<Untracked>,
    /// In the repo, not linked on this machine. Sorted by path.
    pub not_applied: Vec<Link>,
}

impl DotfilesReport {
    /// True when something under `~` exists only on this machine.
    #[must_use]
    pub fn has_local_only_work(&self) -> bool {
        !self.not_tracked.is_empty()
    }
}

/// Something under `~` that the repo doesn't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Untracked {
    /// Relative to `~`.
    pub path: PathBuf,
    pub kind: UntrackedKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UntrackedKind {
    /// A file, or a symlink that doesn't point into the repo.
    File,
    /// A folder with at least one file that isn't ignored.
    Dir,
    /// A real file or folder where the repo's link should be. Its content
    /// may differ from the repo's, so it counts as not tracked.
    InTheWay,
}

/// A file in `<repo>/home/` that isn't linked under `~`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Relative to `~` and to `<repo>/home/`.
    pub path: PathBuf,
    pub state: LinkState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkState {
    /// Nothing at the path under `~`.
    Missing,
    /// A symlink that points somewhere other than the repo's file.
    Elsewhere { target: PathBuf },
}

/// The `dotfiles` check couldn't finish.
#[derive(Debug, thiserror::Error)]
pub enum DotfilesError {
    #[error("could not read {}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("dotfiles repo {} has no home/ folder", repo.display())]
    NoHomeFolder { repo: PathBuf },

    #[error("invalid glob {pattern:?} in {}", path.display())]
    Glob {
        path: PathBuf,
        pattern: String,
        #[source]
        source: globset::Error,
    },
}

/// Compares `<repo>/home/` with `home`. Reads only; changes nothing.
///
/// # Errors
///
/// Fails when the repo has no `home/` folder, a folder or the ignore file
/// can't be read, or the ignore file has an invalid glob.
pub fn check(repo: &Path, home: &Path) -> Result<DotfilesReport, DotfilesError> {
    let repo_home = repo.join("home");
    if kind_of(&repo_home)? != Kind::Dir {
        return Err(DotfilesError::NoHomeFolder {
            repo: repo.to_path_buf(),
        });
    }
    let ignore = ignore_set(&repo.join("home-ignore.txt"))?;

    let mut not_applied = Vec::new();
    let mut not_tracked = Vec::new();
    for path in repo_files(&repo_home, Path::new(""))? {
        let expected = repo_home.join(&path);
        let at_home = home.join(&path);
        match kind_of(&at_home)? {
            Kind::Missing => not_applied.push(Link {
                path,
                state: LinkState::Missing,
            }),
            Kind::Symlink => {
                if !points_to(&at_home, &expected)? {
                    let target = link_target(&at_home)?;
                    not_applied.push(Link {
                        path,
                        state: LinkState::Elsewhere { target },
                    });
                }
            }
            Kind::File | Kind::Dir => not_tracked.push(Untracked {
                path,
                kind: UntrackedKind::InTheWay,
            }),
        }
    }

    let walk = Walk {
        home,
        repo,
        repo_home: &repo_home,
        ignore: &ignore,
    };
    walk.untracked(Path::new(""), &mut not_tracked)?;
    not_tracked.sort_by(|a, b| a.path.cmp(&b.path));

    Ok(DotfilesReport {
        repo: repo.to_path_buf(),
        home: home.to_path_buf(),
        not_tracked,
        not_applied,
    })
}

/// Walks `~` for what the repo doesn't have.
struct Walk<'a> {
    home: &'a Path,
    repo: &'a Path,
    repo_home: &'a Path,
    ignore: &'a GlobSet,
}

impl Walk<'_> {
    /// Adds what's untracked in `dir` (relative to `~`) to `found`. Goes
    /// into a folder only when `home/` has the same folder, so `~/.config`
    /// is listed by what's inside it.
    fn untracked(&self, dir: &Path, found: &mut Vec<Untracked>) -> Result<(), DotfilesError> {
        for name in list(&self.home.join(dir))? {
            // At the top of ~, only dotfiles count.
            if dir.as_os_str().is_empty() && !name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = dir.join(&name);
            if self.ignore.is_match(&path) {
                continue;
            }
            let in_repo = kind_of(&self.repo_home.join(&path))?;
            let at_home = self.home.join(&path);
            match (in_repo, kind_of(&at_home)?) {
                // Tracked files are covered by the link check.
                (Kind::File | Kind::Symlink, _) | (_, Kind::Missing) => {}
                (Kind::Dir, Kind::Dir) => self.untracked(&path, found)?,
                // A link into the repo is tracked, such as a whole linked
                // folder.
                (_, Kind::Symlink) if points_into(&at_home, self.repo)? => {}
                (_, Kind::Dir) => {
                    if self.has_unignored(&path)? {
                        found.push(Untracked {
                            path,
                            kind: UntrackedKind::Dir,
                        });
                    }
                }
                (_, Kind::File | Kind::Symlink) => found.push(Untracked {
                    path,
                    kind: UntrackedKind::File,
                }),
            }
        }
        Ok(())
    }

    /// Like git: a folder counts only if something inside it isn't ignored.
    fn has_unignored(&self, dir: &Path) -> Result<bool, DotfilesError> {
        for name in list(&self.home.join(dir))? {
            let path = dir.join(name);
            if self.ignore.is_match(&path) {
                continue;
            }
            if kind_of(&self.home.join(&path))? != Kind::Dir || self.has_unignored(&path)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The globs in `home-ignore.txt`, relative to `~`. `*` and `?` stay within
/// one path segment; `**` crosses segments. A missing file ignores nothing.
fn ignore_set(path: &Path) -> Result<GlobSet, DotfilesError> {
    let patterns = read_lines(path).map_err(|source| DotfilesError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(&pattern)
            .literal_separator(true)
            .build()
            .map_err(|source| DotfilesError::Glob {
                path: path.to_path_buf(),
                pattern: pattern.clone(),
                source,
            })?;
        builder.add(glob);
    }
    builder.build().map_err(|source| DotfilesError::Glob {
        path: path.to_path_buf(),
        pattern: String::new(),
        source,
    })
}

/// Files under `<repo>/home/<dir>`, relative to `<repo>/home/`, sorted.
/// Skips `.DS_Store`.
fn repo_files(repo_home: &Path, dir: &Path) -> Result<Vec<PathBuf>, DotfilesError> {
    let mut files = Vec::new();
    for name in list(&repo_home.join(dir))? {
        if name == ".DS_Store" {
            continue;
        }
        let path = dir.join(name);
        if kind_of(&repo_home.join(&path))? == Kind::Dir {
            files.extend(repo_files(repo_home, &path)?);
        } else {
            files.push(path);
        }
    }
    Ok(files)
}

/// What's at a path, without following a symlink at the end of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Missing,
    File,
    Dir,
    Symlink,
}

fn kind_of(path: &Path) -> Result<Kind, DotfilesError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => Ok(Kind::Symlink),
        Ok(meta) if meta.is_dir() => Ok(Kind::Dir),
        // Anything else that exists (sockets, fifos) counts as a file.
        Ok(_) => Ok(Kind::File),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(Kind::Missing)
        }
        Err(source) => Err(DotfilesError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Names in a folder, sorted.
fn list(dir: &Path) -> Result<Vec<std::ffi::OsString>, DotfilesError> {
    let io_error = |source| DotfilesError::Io {
        path: dir.to_path_buf(),
        source,
    };
    let mut names = std::fs::read_dir(dir)
        .map_err(io_error)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(io_error)?;
    names.sort();
    Ok(names)
}

/// Where a symlink points, made absolute against the link's folder.
fn link_target(link: &Path) -> Result<PathBuf, DotfilesError> {
    let target = std::fs::read_link(link).map_err(|source| DotfilesError::Io {
        path: link.to_path_buf(),
        source,
    })?;
    Ok(match link.parent() {
        Some(parent) if target.is_relative() => parent.join(target),
        _ => target,
    })
}

/// True when the symlink at `link` leads to `expected`, compared as written
/// or after resolving both (for `..` and symlinked folders such as
/// `/tmp`).
fn points_to(link: &Path, expected: &Path) -> Result<bool, DotfilesError> {
    if link_target(link)? == expected {
        return Ok(true);
    }
    Ok(match (link.canonicalize(), expected.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    })
}

/// True when the symlink at `link` leads somewhere inside `dir`.
fn points_into(link: &Path, dir: &Path) -> Result<bool, DotfilesError> {
    if link_target(link)?.starts_with(dir) {
        return Ok(true);
    }
    Ok(match (link.canonicalize(), dir.canonicalize()) {
        (Ok(a), Ok(b)) => a.starts_with(b),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    /// A temp folder with `repo/` (holding `home/`) and `home/`.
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

        fn repo_file(&self, path: &str) -> PathBuf {
            write(&self.repo.join("home").join(path))
        }

        fn home_file(&self, path: &str) -> PathBuf {
            write(&self.home.join(path))
        }

        /// Links `~/<path>` to the repo's copy.
        fn link(&self, path: &str) {
            let at_home = self.home.join(path);
            fs::create_dir_all(at_home.parent().unwrap()).unwrap();
            symlink(self.repo.join("home").join(path), at_home).unwrap();
        }

        fn ignore(&self, text: &str) {
            fs::write(self.repo.join("home-ignore.txt"), text).unwrap();
        }

        fn check(&self) -> DotfilesReport {
            check(&self.repo, &self.home).unwrap()
        }

        fn untracked(&self) -> Vec<(String, UntrackedKind)> {
            self.check()
                .not_tracked
                .into_iter()
                .map(|u| (u.path.display().to_string(), u.kind))
                .collect()
        }
    }

    fn write(path: &Path) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
        path.to_path_buf()
    }

    use UntrackedKind::{Dir, File, InTheWay};

    #[test]
    fn linked_files_are_clean() {
        let s = Setup::new();
        s.repo_file(".zshrc");
        s.repo_file(".config/ghostty/config");
        s.link(".zshrc");
        s.link(".config/ghostty/config");

        let report = s.check();

        assert_eq!(report.not_applied, []);
        assert_eq!(report.not_tracked, []);
        assert!(!report.has_local_only_work());
    }

    #[test]
    fn missing_and_wrong_links_are_not_applied() {
        let s = Setup::new();
        s.repo_file(".vimrc");
        s.repo_file(".zshrc");
        let other = s.home_file("old/.zshrc");
        symlink(&other, s.home.join(".zshrc")).unwrap();

        let report = s.check();

        assert_eq!(
            report.not_applied,
            [
                Link {
                    path: ".vimrc".into(),
                    state: LinkState::Missing
                },
                Link {
                    path: ".zshrc".into(),
                    state: LinkState::Elsewhere { target: other }
                },
            ]
        );
        // Not applied alone isn't local-only.
        assert!(!report.has_local_only_work());
    }

    #[test]
    fn a_relative_link_into_the_repo_is_applied() {
        let s = Setup::new();
        s.repo_file(".vimrc");
        symlink("../repo/home/.vimrc", s.home.join(".vimrc")).unwrap();

        assert_eq!(s.check().not_applied, []);
    }

    #[test]
    fn a_real_file_where_a_link_belongs_is_in_the_way_and_local_only() {
        let s = Setup::new();
        s.repo_file(".gitconfig");
        s.home_file(".gitconfig");

        let report = s.check();

        assert_eq!(s.untracked(), [(".gitconfig".into(), InTheWay)]);
        assert_eq!(report.not_applied, []);
        assert!(report.has_local_only_work());
    }

    #[test]
    fn only_dotfiles_at_the_top_of_home_count() {
        let s = Setup::new();
        s.home_file(".npmrc");
        s.home_file("Documents/notes.txt");
        s.home_file("todo.txt");

        assert_eq!(s.untracked(), [(".npmrc".into(), File)]);
    }

    #[test]
    fn goes_into_folders_the_repo_has_and_lists_the_rest_whole() {
        let s = Setup::new();
        s.repo_file(".config/ghostty/config");
        s.link(".config/ghostty/config");
        s.home_file(".config/ghostty/themes/dark");
        s.home_file(".config/zed/settings.json");
        s.home_file(".config/zed/keymap.json");
        s.home_file(".aws/credentials");

        assert_eq!(
            s.untracked(),
            [
                (".aws".into(), Dir),
                (".config/ghostty/themes".into(), Dir),
                (".config/zed".into(), Dir),
            ]
        );
    }

    #[test]
    fn ignored_paths_and_folders_with_only_ignored_or_no_files_are_skipped() {
        let s = Setup::new();
        s.ignore("# caches\n.cache\n.codex/*.json\n**/.DS_Store\n.zcompdump*\n");
        s.home_file(".cache/x/y");
        s.home_file(".zcompdump-host-5.9");
        s.home_file(".DS_Store");
        s.home_file(".docker/.DS_Store");
        fs::create_dir_all(s.home.join(".empty/inner")).unwrap();
        s.home_file(".codex/auth.json");
        s.home_file(".codex/sub/kept.json");

        // `*` stays within one segment, so .codex/sub/kept.json isn't
        // ignored and .codex/ is listed.
        assert_eq!(s.untracked(), [(".codex".into(), Dir)]);
    }

    #[test]
    fn a_link_into_the_repo_is_tracked_and_one_elsewhere_is_not() {
        let s = Setup::new();
        fs::create_dir_all(s.repo.join("skills")).unwrap();
        symlink(s.repo.join("skills"), s.home.join(".skills")).unwrap();
        let elsewhere = s.home_file("elsewhere");
        symlink(elsewhere, s.home.join(".linked")).unwrap();

        assert_eq!(s.untracked(), [(".linked".into(), File)]);
    }

    #[test]
    fn repo_ds_store_files_are_not_expected_links() {
        let s = Setup::new();
        s.repo_file(".DS_Store");
        s.repo_file(".config/.DS_Store");

        assert_eq!(s.check().not_applied, []);
    }

    #[test]
    fn a_repo_without_home_is_an_error() {
        let s = Setup::new();
        fs::remove_dir(s.repo.join("home")).unwrap();

        let err = check(&s.repo, &s.home).unwrap_err();

        assert!(matches!(err, DotfilesError::NoHomeFolder { .. }), "{err}");
    }

    #[test]
    fn an_invalid_glob_is_an_error_naming_it() {
        let s = Setup::new();
        s.ignore(".cache\n[oops\n");

        let err = check(&s.repo, &s.home).unwrap_err();

        assert!(
            err.to_string().starts_with("invalid glob \"[oops\""),
            "{err}"
        );
    }
}

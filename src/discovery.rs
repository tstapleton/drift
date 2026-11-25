//! Finds repos at `<root>/<owner>/<repo>` and their worktrees.

use std::io;
use std::path::{Path, PathBuf};

use crate::git::{DefaultBranch, Git, GitError, RepoProbe, WorktreeEntry};
use crate::pool::parallel_map;

/// How a repo is laid out on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoKind {
    /// A normal clone: the repo directory is its one main worktree.
    Clone,
    /// A bare repo, at `<repo>/.git` or `<repo>` itself, holding worktrees.
    Bare,
}

/// One repo found under a root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub owner: String,
    pub name: String,
    /// `<root>/<owner>/<repo>` as found on disk.
    pub path: PathBuf,
    pub kind: RepoKind,
    pub default_branch: Option<DefaultBranch>,
    /// Working directories only; a bare repo's own entry is left out. The
    /// main worktree of a clone comes first, the rest are sorted by path.
    pub worktrees: Vec<WorktreeEntry>,
}

/// Discovery failed.
#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("could not read {}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error(transparent)]
    Git(#[from] GitError),
}

/// Finds every repo exactly two levels below each root, with its worktrees
/// and default branch, asking git about up to `workers` directories at
/// once. Repos come out sorted by root, then owner, then name.
///
/// # Errors
///
/// Fails when a root or owner directory can't be read, or when git fails
/// on a directory that is a repo.
pub fn discover(
    git: &impl Git,
    roots: &[PathBuf],
    workers: usize,
) -> Result<Vec<Repo>, DiscoveryError> {
    let mut candidates = Vec::new();
    for root in roots {
        for owner_dir in subdirectories(root)? {
            let owner = dir_name(&owner_dir);
            for repo_dir in subdirectories(&owner_dir)? {
                candidates.push((owner.clone(), repo_dir));
            }
        }
    }

    let found = parallel_map(&candidates, workers, |(owner, dir)| {
        inspect(git, owner, dir)
    });
    let mut repos = Vec::new();
    for repo in found {
        repos.extend(repo?);
    }
    Ok(repos)
}

/// The repo at `dir`, or `None` when `dir` isn't one (see [`classify`]).
fn inspect(git: &impl Git, owner: &str, dir: &Path) -> Result<Option<Repo>, DiscoveryError> {
    let Some(probe) = git.probe(dir)? else {
        return Ok(None);
    };
    // git may resolve symlinks (macOS's /var is /private/var), so compare
    // canonical paths.
    let probe = RepoProbe {
        bare: probe.bare,
        git_dir: canonical(&probe.git_dir)?,
        common_dir: canonical(&probe.common_dir)?,
    };
    let Some(kind) = classify(&canonical(dir)?, &probe) else {
        return Ok(None);
    };

    let mut worktrees = git.worktrees(dir)?;
    // git lists the main worktree (or the bare repo) first; keep it there
    // and put the linked ones in a stable order.
    if let Some(linked) = worktrees.get_mut(1..) {
        linked.sort_by(|a, b| a.path.cmp(&b.path));
    }
    worktrees.retain(|w| !w.bare);

    let default_branch = git.default_branch(dir, kind == RepoKind::Bare)?;

    Ok(Some(Repo {
        owner: owner.to_owned(),
        name: dir_name(dir),
        path: dir.to_path_buf(),
        kind,
        default_branch,
        worktrees,
    }))
}

/// What a directory two levels under a root is, given what git says about
/// it. `dir` and the probe's paths must be canonical. `None` means skip.
fn classify(dir: &Path, probe: &RepoProbe) -> Option<RepoKind> {
    // A linked worktree: it belongs to a repo somewhere else.
    if probe.git_dir != probe.common_dir {
        return None;
    }
    // Otherwise the git dir must be this directory's own: `<dir>/.git`, or
    // `<dir>` itself for a bare repo. Anything else means git found a repo
    // not rooted here: a parent directory is a repo, `dir` is the `.git` of
    // a parent, or `.git` points somewhere else.
    let in_dot_git = probe.git_dir == dir.join(".git");
    let is_dir = probe.git_dir == dir;
    match (probe.bare, in_dot_git, is_dir) {
        (true, true, _) | (true, _, true) => Some(RepoKind::Bare),
        (false, true, _) => Some(RepoKind::Clone),
        _ => None,
    }
}

/// The directories directly inside `dir`, sorted. Files are skipped.
fn subdirectories(dir: &Path) -> Result<Vec<PathBuf>, DiscoveryError> {
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| io_error(dir, e))? {
        let path = entry.map_err(|e| io_error(dir, e))?.path();
        if path.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn canonical(path: &Path) -> Result<PathBuf, DiscoveryError> {
    std::fs::canonicalize(path).map_err(|e| io_error(path, e))
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned())
}

fn io_error(path: &Path, source: io::Error) -> DiscoveryError {
    DiscoveryError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(bare: bool, git_dir: &str, common_dir: &str) -> RepoProbe {
        RepoProbe {
            bare,
            git_dir: git_dir.into(),
            common_dir: common_dir.into(),
        }
    }

    #[test]
    fn classify_normal_clone() {
        let dir = Path::new("/c/o/r");
        assert_eq!(
            classify(dir, &probe(false, "/c/o/r/.git", "/c/o/r/.git")),
            Some(RepoKind::Clone)
        );
    }

    #[test]
    fn classify_worktrunk_bare_repo() {
        let dir = Path::new("/c/o/r");
        assert_eq!(
            classify(dir, &probe(true, "/c/o/r/.git", "/c/o/r/.git")),
            Some(RepoKind::Bare)
        );
    }

    #[test]
    fn classify_bare_repo_in_the_directory_itself() {
        let dir = Path::new("/c/o/r");
        assert_eq!(
            classify(dir, &probe(true, "/c/o/r", "/c/o/r")),
            Some(RepoKind::Bare)
        );
    }

    #[test]
    fn classify_skips_linked_worktree() {
        let dir = Path::new("/c/o/r.feature");
        assert_eq!(
            classify(
                dir,
                &probe(false, "/c/o/r/.git/worktrees/r.feature", "/c/o/r/.git")
            ),
            None
        );
    }

    #[test]
    fn classify_skips_directory_inside_another_repo() {
        let dir = Path::new("/c/o/sub");
        assert_eq!(classify(dir, &probe(false, "/c/o/.git", "/c/o/.git")), None);
        assert_eq!(classify(dir, &probe(false, "/c/.git", "/c/.git")), None);
    }

    #[test]
    fn classify_skips_the_git_dir_of_a_non_bare_repo() {
        // `<owner>/.git` when the owner directory is itself a repo.
        let dir = Path::new("/c/o/.git");
        assert_eq!(classify(dir, &probe(false, "/c/o/.git", "/c/o/.git")), None);
    }

    #[test]
    fn classify_skips_git_dir_elsewhere() {
        // A `.git` file pointing to a separate git dir.
        let dir = Path::new("/c/o/r");
        assert_eq!(
            classify(dir, &probe(false, "/elsewhere/r.git", "/elsewhere/r.git")),
            None
        );
    }
}

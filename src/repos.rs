//! The `repos` check: discover, fetch, and read status for every repo.

use std::path::PathBuf;

use crate::discovery::{DiscoveryError, discover};
use crate::filter::Pattern;
use crate::git::{Git, GitError};
use crate::pool::parallel_map;
use crate::status::{RepoReport, repo_status};

/// How many repos, or apps, to work on at once when the config doesn't
/// say.
pub const DEFAULT_CONCURRENCY: usize = 8;

/// The `repos` check failed.
#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),

    #[error(transparent)]
    Git(#[from] GitError),

    /// Filters that matched no repo, most likely typos.
    #[error("no repo matches {}", .0.join(", "))]
    NoMatch(Vec<String>),
}

/// Finds every repo under `roots`, drops those matching `exclude`, keeps
/// those matching `filters` (all of them when `filters` is empty), then
/// fetches each one and reads its status, working on up to `workers` repos
/// at once. A failed fetch is recorded in the repo's report and does not
/// stop the run.
///
/// # Errors
///
/// Fails when discovery fails, a git call other than fetch fails, or a
/// filter matches no repo.
pub fn check(
    git: &impl Git,
    roots: &[PathBuf],
    filters: &[Pattern],
    exclude: &[Pattern],
    workers: usize,
) -> Result<Vec<RepoReport>, CheckError> {
    let mut repos = discover(git, roots, workers)?;
    repos.retain(|r| !exclude.iter().any(|e| e.matches(&r.owner, &r.name)));
    if !filters.is_empty() {
        let unmatched: Vec<String> = filters
            .iter()
            .filter(|f| !repos.iter().any(|r| f.matches(&r.owner, &r.name)))
            .map(ToString::to_string)
            .collect();
        if !unmatched.is_empty() {
            return Err(CheckError::NoMatch(unmatched));
        }
        repos.retain(|r| filters.iter().any(|f| f.matches(&r.owner, &r.name)));
    }
    parallel_map(&repos, workers, |repo| {
        let fetch_error = match git.fetch(&repo.path) {
            Ok(()) => None,
            Err(GitError::Failed { stderr, .. }) => Some(fetch_failure_reason(&stderr)),
            Err(other) => return Err(other),
        };
        let mut report = repo_status(git, repo)?;
        report.fetch_error = fetch_error;
        Ok(report)
    })
    .into_iter()
    .collect::<Result<Vec<_>, GitError>>()
    .map_err(CheckError::from)
}

/// A one-line reason for a failed fetch, from git's stderr: the first line
/// that isn't a warning or hint, without a `fatal:`, `error:` or `ssh:`
/// prefix. The first line is usually the specific one ("Could not resolve
/// hostname", "Permission denied"); later ones are generic.
fn fetch_failure_reason(stderr: &str) -> String {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| {
            !line.is_empty() && !line.starts_with("warning:") && !line.starts_with("hint:")
        })
        .map_or("git fetch failed", |line| {
            ["fatal: ", "error: ", "ssh: "]
                .into_iter()
                .find_map(|prefix| line.strip_prefix(prefix))
                .unwrap_or(line)
        })
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_failure_reason_uses_the_first_fatal_line() {
        let stderr = "fatal: '/tmp/r.git' does not appear to be a git repository\n\
                      fatal: Could not read from remote repository.\n\n\
                      Please make sure you have the correct access rights\n";
        assert_eq!(
            fetch_failure_reason(stderr),
            "'/tmp/r.git' does not appear to be a git repository"
        );
    }

    #[test]
    fn fetch_failure_reason_prefers_the_specific_first_line() {
        let offline = "ssh: Could not resolve hostname github.com: nodename nor servname provided\n\
                       fatal: Could not read from remote repository.\n";
        assert_eq!(
            fetch_failure_reason(offline),
            "Could not resolve hostname github.com: nodename nor servname provided"
        );
        let auth = "git@github.com: Permission denied (publickey).\n\
                    fatal: Could not read from remote repository.\n";
        assert_eq!(
            fetch_failure_reason(auth),
            "git@github.com: Permission denied (publickey)."
        );
        let stderr = "warning: something\nerror: cannot lock ref 'refs/remotes/origin/x'\n";
        assert_eq!(
            fetch_failure_reason(stderr),
            "cannot lock ref 'refs/remotes/origin/x'"
        );
    }

    #[test]
    fn fetch_failure_reason_falls_back_to_first_line_or_a_placeholder() {
        assert_eq!(
            fetch_failure_reason("\n  something odd  \nmore\n"),
            "something odd"
        );
        assert_eq!(fetch_failure_reason(""), "git fetch failed");
    }
}

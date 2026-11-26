//! The status of every worktree in a repo, classified into the spec's states.

use std::path::PathBuf;

use crate::discovery::{Repo, RepoKind};
use crate::git::{Commit, DefaultBranch, Git, GitError, StatusReport, WorktreeEntry};

/// A worktree state from `SPEC.md`. The order is the priority order: when a
/// worktree has several states, the first one sets its color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    /// Merge or rebase in progress, or unmerged paths.
    Conflict,
    /// Staged or unstaged changes to tracked files.
    Uncommitted,
    /// Untracked files that are not ignored.
    Untracked,
    /// Ahead of upstream, or of the default branch when there is no upstream.
    Unpushed,
    /// Behind upstream.
    Behind,
    /// The branch had an upstream that no longer exists.
    UpstreamGone,
    /// The branch was never pushed.
    NoUpstream,
    /// `HEAD` is detached.
    Detached,
    /// None of the above.
    Clean,
}

/// Everything drift reports about one worktree that exists on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeStatus {
    /// Never empty; `[Clean]` when nothing else applies. Sorted by priority.
    pub states: Vec<State>,
    pub upstream: Option<String>,
    pub untracked: Vec<String>,
    /// Commits not on the upstream (or on `origin/<default>` when there is
    /// no usable upstream), newest first.
    pub unpushed: Vec<Commit>,
    pub behind: u32,
    /// Committer time of `HEAD` in seconds since the Unix epoch. `None` on a
    /// branch with no commits yet.
    pub last_commit: Option<i64>,
}

/// One worktree and its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeReport {
    pub path: PathBuf,
    pub branch: Option<String>,
    /// `None` when the worktree's directory is gone (git calls it
    /// prunable), so there is no status to read.
    pub status: Option<WorktreeStatus>,
}

/// One repo and the status of each of its worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoReport {
    pub owner: String,
    pub name: String,
    pub path: PathBuf,
    pub kind: RepoKind,
    pub default_branch: Option<DefaultBranch>,
    pub stash_count: usize,
    /// Why the fetch failed, when it did. The rest of the report is then
    /// based on the remote-tracking refs already on disk.
    pub fetch_error: Option<String>,
    pub worktrees: Vec<WorktreeReport>,
}

impl State {
    /// Whether this state means work exists here that isn't on the remote.
    /// Behind, no upstream, detached and clean don't; their unpushed
    /// commits, if any, show up as [`State::Unpushed`].
    #[must_use]
    pub fn is_local_only(self) -> bool {
        match self {
            Self::Conflict
            | Self::Uncommitted
            | Self::Untracked
            | Self::Unpushed
            | Self::UpstreamGone => true,
            Self::Behind | Self::NoUpstream | Self::Detached | Self::Clean => false,
        }
    }
}

impl WorktreeReport {
    /// Whether this worktree holds work that exists only on this machine.
    /// A worktree whose directory is gone counts: whatever was uncommitted
    /// in it is lost, and that should be looked at.
    #[must_use]
    pub fn has_local_only_work(&self) -> bool {
        self.status
            .as_ref()
            .is_none_or(|status| status.states.iter().any(|s| s.is_local_only()))
    }
}

impl RepoReport {
    /// Whether the repo has a stash or any worktree with local-only work.
    #[must_use]
    pub fn has_local_only_work(&self) -> bool {
        self.stash_count > 0
            || self
                .worktrees
                .iter()
                .any(WorktreeReport::has_local_only_work)
    }
}

/// Reads the status of every worktree in `repo`, plus the repo's stash
/// count.
///
/// # Errors
///
/// Fails when any git call fails.
pub fn repo_status(git: &impl Git, repo: &Repo) -> Result<RepoReport, GitError> {
    let stash_count = git.stash_count(&repo.path)?;
    let worktrees = repo
        .worktrees
        .iter()
        .map(|entry| worktree_report(git, entry, repo.default_branch.as_ref()))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(RepoReport {
        owner: repo.owner.clone(),
        name: repo.name.clone(),
        path: repo.path.clone(),
        kind: repo.kind,
        default_branch: repo.default_branch.clone(),
        stash_count,
        fetch_error: None,
        worktrees,
    })
}

fn worktree_report(
    git: &impl Git,
    entry: &WorktreeEntry,
    default_branch: Option<&DefaultBranch>,
) -> Result<WorktreeReport, GitError> {
    let status = if entry.prunable.is_some() {
        None
    } else {
        Some(worktree_status(git, entry, default_branch)?)
    };
    Ok(WorktreeReport {
        path: entry.path.clone(),
        branch: entry.branch.clone(),
        status,
    })
}

fn worktree_status(
    git: &impl Git,
    entry: &WorktreeEntry,
    default_branch: Option<&DefaultBranch>,
) -> Result<WorktreeStatus, GitError> {
    let path = &entry.path;
    let report = git.status(path)?;
    let in_progress = git.operation_in_progress(path)?;
    let unpushed = unpushed_commits(git, entry, &report, default_branch)?;
    let last_commit = match report.oid {
        Some(_) => Some(git.last_commit_time(path)?),
        None => None,
    };
    let states = classify(&report, in_progress, unpushed.len());

    Ok(WorktreeStatus {
        states,
        behind: report.ahead_behind.map_or(0, |(_, behind)| behind),
        upstream: report.upstream,
        untracked: report.untracked,
        unpushed,
        last_commit,
    })
}

/// Commits that exist only here: ahead of the upstream when it exists,
/// otherwise ahead of `origin/<default branch>`. Empty when there is
/// nothing to compare against. Only asks git for the list when the base is
/// known to exist, so no extra call is needed to check it.
fn unpushed_commits(
    git: &impl Git,
    entry: &WorktreeEntry,
    report: &StatusReport,
    default_branch: Option<&DefaultBranch>,
) -> Result<Vec<Commit>, GitError> {
    if report.oid.is_none() {
        return Ok(Vec::new());
    }
    let base = match (report.ahead_behind, default_branch) {
        // Up to date with the upstream, or nothing to compare against.
        (Some((0, _)), _) | (None, None) => return Ok(Vec::new()),
        (None, Some(default)) if !default.on_origin => return Ok(Vec::new()),
        // git reported ahead/behind, so the upstream exists.
        (Some(_), _) => "@{upstream}".to_owned(),
        (None, Some(default)) => format!("refs/remotes/origin/{}", default.name),
    };
    git.commits_since(&entry.path, &base)
}

/// The states of a worktree, sorted by priority.
fn classify(report: &StatusReport, in_progress: bool, unpushed: usize) -> Vec<State> {
    let mut states = Vec::new();
    if in_progress || report.unmerged > 0 {
        states.push(State::Conflict);
    }
    if report.changed > 0 {
        states.push(State::Uncommitted);
    }
    if !report.untracked.is_empty() {
        states.push(State::Untracked);
    }
    if unpushed > 0 {
        states.push(State::Unpushed);
    }
    if report.ahead_behind.is_some_and(|(_, behind)| behind > 0) {
        states.push(State::Behind);
    }
    match (&report.branch, &report.upstream, report.ahead_behind) {
        (None, _, _) => states.push(State::Detached),
        (Some(_), Some(_), None) => states.push(State::UpstreamGone),
        (Some(_), None, _) => states.push(State::NoUpstream),
        (Some(_), Some(_), Some(_)) => {}
    }
    if states.is_empty() {
        states.push(State::Clean);
    }
    states.sort_unstable();
    states
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wt(states: &[State]) -> WorktreeReport {
        WorktreeReport {
            path: "/c/o/r".into(),
            branch: Some("main".into()),
            status: Some(WorktreeStatus {
                states: states.to_vec(),
                upstream: None,
                untracked: vec![],
                unpushed: vec![],
                behind: 0,
                last_commit: None,
            }),
        }
    }

    fn repo_with(stash_count: usize, worktrees: Vec<WorktreeReport>) -> RepoReport {
        RepoReport {
            owner: "o".into(),
            name: "r".into(),
            path: "/c/o/r".into(),
            kind: RepoKind::Clone,
            default_branch: None,
            stash_count,
            fetch_error: None,
            worktrees,
        }
    }

    #[test]
    fn local_only_states_follow_the_spec_purpose() {
        let local = [
            State::Conflict,
            State::Uncommitted,
            State::Untracked,
            State::Unpushed,
            State::UpstreamGone,
        ];
        let not_local = [
            State::Behind,
            State::NoUpstream,
            State::Detached,
            State::Clean,
        ];
        for state in local {
            assert!(state.is_local_only(), "{state:?}");
            assert!(wt(&[state]).has_local_only_work(), "{state:?}");
        }
        for state in not_local {
            assert!(!state.is_local_only(), "{state:?}");
            assert!(!wt(&[state]).has_local_only_work(), "{state:?}");
        }
        assert!(wt(&[State::Behind, State::Untracked]).has_local_only_work());
    }

    #[test]
    fn directory_gone_is_local_only() {
        let gone = WorktreeReport {
            status: None,
            ..wt(&[])
        };
        assert!(gone.has_local_only_work());
    }

    #[test]
    fn repo_is_local_only_with_a_stash_or_a_local_only_worktree() {
        let clean = || wt(&[State::Clean]);
        assert!(!repo_with(0, vec![clean(), wt(&[State::Behind])]).has_local_only_work());
        assert!(!repo_with(0, vec![]).has_local_only_work());
        assert!(repo_with(1, vec![clean()]).has_local_only_work());
        assert!(repo_with(0, vec![clean(), wt(&[State::Unpushed])]).has_local_only_work());
    }

    fn tracking(ahead: u32, behind: u32) -> StatusReport {
        StatusReport {
            oid: Some("abc".into()),
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),
            ahead_behind: Some((ahead, behind)),
            ..StatusReport::default()
        }
    }

    #[test]
    fn clean_when_nothing_applies() {
        assert_eq!(classify(&tracking(0, 0), false, 0), [State::Clean]);
    }

    #[test]
    fn conflict_from_unmerged_paths_or_operation_in_progress() {
        let unmerged = StatusReport {
            unmerged: 1,
            ..tracking(0, 0)
        };
        assert_eq!(classify(&unmerged, false, 0), [State::Conflict]);
        assert_eq!(classify(&tracking(0, 0), true, 0), [State::Conflict]);
    }

    #[test]
    fn uncommitted_and_untracked() {
        let report = StatusReport {
            changed: 2,
            untracked: vec!["a".into()],
            ..tracking(0, 0)
        };
        assert_eq!(
            classify(&report, false, 0),
            [State::Uncommitted, State::Untracked]
        );
    }

    #[test]
    fn ahead_and_behind_upstream() {
        assert_eq!(
            classify(&tracking(2, 3), false, 2),
            [State::Unpushed, State::Behind]
        );
    }

    #[test]
    fn upstream_gone_with_unpushed_commits() {
        let report = StatusReport {
            ahead_behind: None,
            ..tracking(0, 0)
        };
        assert_eq!(
            classify(&report, false, 2),
            [State::Unpushed, State::UpstreamGone]
        );
        assert_eq!(classify(&report, false, 0), [State::UpstreamGone]);
    }

    #[test]
    fn no_upstream_with_and_without_commits() {
        let report = StatusReport {
            upstream: None,
            ahead_behind: None,
            ..tracking(0, 0)
        };
        assert_eq!(classify(&report, false, 0), [State::NoUpstream]);
        assert_eq!(
            classify(&report, false, 1),
            [State::Unpushed, State::NoUpstream]
        );
    }

    #[test]
    fn detached_is_not_also_no_upstream() {
        let report = StatusReport {
            oid: Some("abc".into()),
            ..StatusReport::default()
        };
        assert_eq!(classify(&report, false, 0), [State::Detached]);
        assert_eq!(
            classify(&report, false, 3),
            [State::Unpushed, State::Detached]
        );
    }

    #[test]
    fn every_state_at_once_comes_out_in_priority_order() {
        let report = StatusReport {
            changed: 1,
            unmerged: 1,
            untracked: vec!["x".into()],
            ..tracking(1, 1)
        };
        assert_eq!(
            classify(&report, true, 1),
            [
                State::Conflict,
                State::Uncommitted,
                State::Untracked,
                State::Unpushed,
                State::Behind,
            ]
        );
    }
}

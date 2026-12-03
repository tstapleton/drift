//! `--json` output. These types are the published schema, kept separate from
//! the internal report types so internal changes don't change the schema by
//! accident. Bump [`SCHEMA_VERSION`] on any breaking change.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::discovery::RepoKind;
use crate::dotfiles::{DotfilesReport, LinkState, UntrackedKind};
use crate::outdated::{Bump, Package};
use crate::software::SoftwareReport;
use crate::status::{RepoReport, State, WorktreeReport, WorktreeStatus};

/// The version in every envelope.
pub const SCHEMA_VERSION: u32 = 1;

/// The wrapper around every check's output, so scripts can tell which check
/// produced it and which schema it follows.
#[derive(Debug, Serialize)]
pub struct Envelope<T> {
    pub version: u32,
    pub command: &'static str,
    pub data: T,
}

#[derive(Debug, Serialize)]
pub struct Repo<'a> {
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a Path,
    /// `clone` or `bare`.
    pub kind: &'static str,
    pub default_branch: Option<&'a str>,
    pub stash_count: usize,
    /// git's reason when the fetch failed; status is then based on the
    /// refs already on disk.
    pub fetch_error: Option<&'a str>,
    /// The repo has a stash or a worktree with local-only work.
    pub local_only: bool,
    pub worktrees: Vec<Worktree<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Worktree<'a> {
    pub path: &'a Path,
    /// `null` when `HEAD` is detached.
    pub branch: Option<&'a str>,
    pub is_default: bool,
    pub local_only: bool,
    /// `null` when the worktree's directory is gone.
    pub status: Option<Status<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Status<'a> {
    /// In priority order; `["clean"]` when nothing else applies.
    pub states: Vec<&'static str>,
    pub upstream: Option<&'a str>,
    pub behind: u32,
    /// Committer time of `HEAD`, seconds since the Unix epoch. `null` on a
    /// branch with no commits.
    pub last_commit: Option<i64>,
    pub untracked: &'a [String],
    /// Newest first.
    pub unpushed: Vec<Commit<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Commit<'a> {
    pub hash: &'a str,
    pub subject: &'a str,
}

/// The `repos` check's envelope.
#[must_use]
pub fn repos(reports: &[RepoReport]) -> Envelope<Vec<Repo<'_>>> {
    Envelope {
        version: SCHEMA_VERSION,
        command: "repos",
        data: reports.iter().map(repo).collect(),
    }
}

fn repo(report: &RepoReport) -> Repo<'_> {
    let default = report.default_branch.as_ref().map(|d| d.name.as_str());
    Repo {
        owner: &report.owner,
        name: &report.name,
        path: &report.path,
        kind: match report.kind {
            RepoKind::Clone => "clone",
            RepoKind::Bare => "bare",
        },
        default_branch: default,
        stash_count: report.stash_count,
        fetch_error: report.fetch_error.as_deref(),
        local_only: report.has_local_only_work(),
        worktrees: report
            .worktrees
            .iter()
            .map(|w| worktree(w, default))
            .collect(),
    }
}

fn worktree<'a>(report: &'a WorktreeReport, default: Option<&str>) -> Worktree<'a> {
    let branch = report.branch.as_deref();
    Worktree {
        path: &report.path,
        branch,
        is_default: branch.is_some() && branch == default,
        local_only: report.has_local_only_work(),
        status: report.status.as_ref().map(status),
    }
}

fn status(status: &WorktreeStatus) -> Status<'_> {
    Status {
        states: status.states.iter().map(|s| state_name(*s)).collect(),
        upstream: status.upstream.as_deref(),
        behind: status.behind,
        last_commit: status.last_commit,
        untracked: &status.untracked,
        unpushed: status
            .unpushed
            .iter()
            .map(|c| Commit {
                hash: &c.hash,
                subject: &c.subject,
            })
            .collect(),
    }
}

fn state_name(state: State) -> &'static str {
    match state {
        State::Conflict => "conflict",
        State::Uncommitted => "uncommitted",
        State::Untracked => "untracked",
        State::Unpushed => "unpushed",
        State::Behind => "behind",
        State::UpstreamGone => "upstream_gone",
        State::NoUpstream => "no_upstream",
        State::Detached => "detached",
        State::Clean => "clean",
    }
}

/// The `dotfiles` check's data.
#[derive(Debug, Serialize)]
pub struct Dotfiles<'a> {
    pub repo: &'a Path,
    /// The home folder compared with `<repo>/home/`.
    pub home: &'a Path,
    /// Something under `~` exists only on this machine.
    pub local_only: bool,
    pub not_tracked: Vec<Untracked>,
    pub not_applied: Vec<Link>,
}

#[derive(Debug, Serialize)]
pub struct Untracked {
    pub path: PathBuf,
    /// `file`, `dir`, or `in_the_way` (a real file where the repo's link
    /// should be).
    pub kind: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Link {
    pub path: PathBuf,
    /// `missing` or `wrong_link`.
    pub state: &'static str,
    /// Where a wrong link points; `null` otherwise.
    pub target: Option<PathBuf>,
}

/// The `software` check's data.
#[derive(Debug, Serialize)]
pub struct Software<'a> {
    pub brewfile: &'a Path,
    /// Something is installed that the repo doesn't track.
    pub local_only: bool,
    pub not_tracked: SoftwareNotTracked<'a>,
    pub not_applied: SoftwareNotApplied<'a>,
    pub outdated: SoftwareOutdated<'a>,
    /// brew's reason when `brew update` failed; `outdated` then uses brew's
    /// cached index.
    pub update_error: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct SoftwareNotTracked<'a> {
    pub formulae: &'a [String],
    pub casks: &'a [String],
    pub apps: Vec<App<'a>>,
}

#[derive(Debug, Serialize)]
pub struct SoftwareNotApplied<'a> {
    pub formulae: &'a [String],
    pub casks: &'a [String],
}

#[derive(Debug, Serialize)]
pub struct SoftwareOutdated<'a> {
    pub formulae: Vec<OutdatedPackage<'a>>,
    pub casks: Vec<OutdatedPackage<'a>>,
}

#[derive(Debug, Serialize)]
pub struct OutdatedPackage<'a> {
    pub name: &'a str,
    pub installed: &'a str,
    pub latest: &'a str,
    /// `major`, `minor`, or `patch`: which part of the version changed;
    /// `null` when it isn't a number.
    pub bump: Option<&'static str>,
    /// The GitHub releases page; `null` when it isn't on GitHub.
    pub url: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct App<'a> {
    pub name: String,
    pub path: &'a Path,
    pub app_store: bool,
}

/// The `dotfiles` check's envelope.
#[must_use]
pub fn dotfiles(report: &DotfilesReport) -> Envelope<Dotfiles<'_>> {
    let home = &report.home;
    Envelope {
        version: SCHEMA_VERSION,
        command: "dotfiles",
        data: Dotfiles {
            repo: &report.repo,
            home: &report.home,
            local_only: report.has_local_only_work(),
            not_tracked: report
                .not_tracked
                .iter()
                .map(|untracked| Untracked {
                    path: home.join(&untracked.path),
                    kind: match untracked.kind {
                        UntrackedKind::File => "file",
                        UntrackedKind::Dir => "dir",
                        UntrackedKind::InTheWay => "in_the_way",
                    },
                })
                .collect(),
            not_applied: report
                .not_applied
                .iter()
                .map(|link| {
                    let (state, target) = match &link.state {
                        LinkState::Missing => ("missing", None),
                        LinkState::Elsewhere { target } => ("wrong_link", Some(target.clone())),
                    };
                    Link {
                        path: home.join(&link.path),
                        state,
                        target,
                    }
                })
                .collect(),
        },
    }
}

/// The `software` check's envelope.
#[must_use]
pub fn software(report: &SoftwareReport) -> Envelope<Software<'_>> {
    let tracked = &report.not_tracked;
    Envelope {
        version: SCHEMA_VERSION,
        command: "software",
        data: Software {
            brewfile: &report.brewfile,
            local_only: report.has_local_only_work(),
            not_tracked: SoftwareNotTracked {
                formulae: &tracked.formulae,
                casks: &tracked.casks,
                apps: tracked
                    .apps
                    .iter()
                    .map(|app| App {
                        name: app.name(),
                        path: &app.path,
                        app_store: app.app_store,
                    })
                    .collect(),
            },
            not_applied: SoftwareNotApplied {
                formulae: &report.not_applied.formulae,
                casks: &report.not_applied.casks,
            },
            outdated: SoftwareOutdated {
                formulae: report.outdated.formulae.iter().map(outdated).collect(),
                casks: report.outdated.casks.iter().map(outdated).collect(),
            },
            update_error: report.update_error.as_deref(),
        },
    }
}

fn outdated(package: &Package) -> OutdatedPackage<'_> {
    OutdatedPackage {
        name: &package.name,
        installed: &package.installed,
        latest: &package.latest,
        bump: package.bump.map(Bump::name),
        url: package.releases_page.as_deref(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        dotfiles as dotfiles_report, edge_cases, software as software_report, spec_example,
    };

    #[test]
    fn spec_example_as_json() {
        let text = serde_json::to_string_pretty(&repos(&spec_example())).unwrap();
        insta::assert_snapshot!(text);
    }

    #[test]
    fn edge_cases_as_json() {
        let text = serde_json::to_string_pretty(&repos(&edge_cases())).unwrap();
        insta::assert_snapshot!(text);
    }

    #[test]
    fn dotfiles_as_json() {
        let text = serde_json::to_string_pretty(&dotfiles(&dotfiles_report())).unwrap();
        insta::assert_snapshot!(text);
    }

    #[test]
    fn software_as_json() {
        let text = serde_json::to_string_pretty(&software(&software_report())).unwrap();
        insta::assert_snapshot!(text);
    }
}

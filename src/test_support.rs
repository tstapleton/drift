//! Hand-built reports shared by the output and JSON tests.

use std::path::PathBuf;

use crate::discovery::RepoKind;
use crate::dotfiles::{DotfilesReport, Link, LinkState, Untracked, UntrackedKind};
use crate::git::{Commit, DefaultBranch};
use crate::outdated::{Bump, Outdated, Package};
use crate::software::{App, NotApplied, NotTracked, SoftwareReport};
use crate::status::{RepoReport, State, WorktreeReport, WorktreeStatus};

pub(crate) const MINUTE: i64 = 60;
pub(crate) const HOUR: i64 = 60 * MINUTE;
pub(crate) const DAY: i64 = 24 * HOUR;
pub(crate) const NOW: i64 = 1_764_000_000;

pub(crate) fn commit(hash: &str, subject: &str) -> Commit {
    Commit {
        hash: format!("{hash}{}", "0".repeat(40 - hash.len())),
        subject: subject.to_owned(),
    }
}

pub(crate) fn status(states: &[State], age: i64) -> WorktreeStatus {
    WorktreeStatus {
        states: states.to_vec(),
        upstream: None,
        untracked: vec![],
        unpushed: vec![],
        behind: 0,
        last_commit: Some(NOW - age),
    }
}

pub(crate) fn worktree(
    branch: Option<&str>,
    dir: &str,
    status: Option<WorktreeStatus>,
) -> WorktreeReport {
    WorktreeReport {
        path: PathBuf::from("/code").join(dir),
        branch: branch.map(str::to_owned),
        status,
    }
}

pub(crate) fn repo(owner: &str, name: &str, worktrees: Vec<WorktreeReport>) -> RepoReport {
    RepoReport {
        owner: owner.to_owned(),
        name: name.to_owned(),
        path: PathBuf::from("/code").join(owner).join(name),
        kind: RepoKind::Bare,
        default_branch: Some(DefaultBranch {
            name: "main".to_owned(),
            on_origin: true,
        }),
        stash_count: 0,
        fetch_error: None,
        worktrees,
    }
}

/// The example from SPEC.md's Output section.
pub(crate) fn spec_example() -> Vec<RepoReport> {
    let zed = WorktreeStatus {
        untracked: vec!["notes/scratch.md".into(), "tmp.log".into()],
        ..status(&[State::Uncommitted, State::Untracked], 4 * HOUR)
    };
    let cleanup = WorktreeStatus {
        unpushed: vec![
            commit("a1b2c3d", "drop mas entries"),
            commit("d4e5f6a", "move Brewfile"),
        ],
        ..status(&[State::Unpushed, State::UpstreamGone], 3 * 7 * DAY)
    };
    let notes_main = WorktreeStatus {
        unpushed: vec![commit("9f8e7d6", "add todo")],
        ..status(&[State::Unpushed], HOUR)
    };

    let mut dotfiles = repo(
        "tstapleton",
        "dotfiles",
        vec![
            worktree(Some("main"), "main", Some(status(&[State::Clean], 2 * DAY))),
            worktree(Some("zed"), "zed", Some(zed)),
            worktree(Some("old-brew-cleanup"), "old-brew-cleanup", Some(cleanup)),
        ],
    );
    dotfiles.stash_count = 1;
    let mut notes = repo(
        "tstapleton",
        "notes",
        vec![worktree(Some("main"), "notes", Some(notes_main))],
    );
    notes.kind = RepoKind::Clone;
    notes.fetch_error = Some(
        "Could not resolve hostname github.com: nodename nor servname provided, or not known"
            .into(),
    );
    vec![dotfiles, notes]
}

/// Everything the spec example doesn't cover.
pub(crate) fn edge_cases() -> Vec<RepoReport> {
    let many = WorktreeStatus {
        untracked: (1..=7).map(|n| format!("file{n}.txt")).collect(),
        unpushed: (1..=6)
            .map(|n| commit(&format!("{n}{n}{n}{n}{n}{n}{n}"), &format!("commit {n}")))
            .collect(),
        behind: 3,
        ..status(
            &[
                State::Conflict,
                State::Untracked,
                State::Unpushed,
                State::Behind,
            ],
            90 * DAY,
        )
    };
    let unborn = WorktreeStatus {
        last_commit: None,
        ..status(&[State::NoUpstream], 0)
    };
    let mut no_default = repo(
        "zoë",
        "no-default",
        vec![worktree(
            Some("main"),
            "x",
            Some(status(&[State::Clean], 30)),
        )],
    );
    no_default.default_branch = None;
    let mut auth = repo("zoë", "private", vec![]);
    auth.fetch_error = Some("git@github.com: Permission denied (publickey).".into());
    auth.stash_count = 2;

    vec![
        repo(
            "acme",
            "service",
            vec![
                worktree(Some("main"), "main", Some(many)),
                worktree(
                    None,
                    "spike",
                    Some(status(&[State::Detached], 2 * 365 * DAY)),
                ),
                worktree(Some("gone"), "gone", None),
                worktree(Some("new"), "new", Some(unborn)),
            ],
        ),
        no_default,
        auth,
    ]
}

/// A `dotfiles` report with one of each kind of item.
pub(crate) fn dotfiles() -> DotfilesReport {
    let untracked = |path: &str, kind| Untracked {
        path: path.into(),
        kind,
    };
    DotfilesReport {
        repo: "/Users/t/code/tstapleton/dotfiles".into(),
        home: "/Users/t".into(),
        not_tracked: vec![
            untracked(".aws", UntrackedKind::Dir),
            untracked(".config/zed/keymap.json", UntrackedKind::File),
            untracked(".gitconfig", UntrackedKind::InTheWay),
        ],
        not_applied: vec![
            Link {
                path: ".vimrc".into(),
                state: LinkState::Missing,
            },
            Link {
                path: ".zshrc".into(),
                state: LinkState::Elsewhere {
                    target: "/Users/t/old/.zshrc".into(),
                },
            },
        ],
    }
}

/// A `software` report with formulae, casks and apps in both lists.
pub(crate) fn software() -> SoftwareReport {
    SoftwareReport {
        brewfile: "/Users/t/code/tstapleton/dotfiles/Brewfile".into(),
        not_tracked: NotTracked {
            formulae: vec!["llm".into(), "oven-sh/bun/bun".into()],
            casks: vec!["slack".into()],
            apps: vec![
                App {
                    path: "/Applications/Loose.app".into(),
                    app_store: false,
                },
                App {
                    path: "/Applications/Things3.app".into(),
                    app_store: true,
                },
            ],
        },
        not_applied: NotApplied {
            formulae: vec!["jq".into()],
            casks: vec!["zed".into()],
        },
        outdated: outdated(),
        update_error: None,
    }
}

/// Outdated packages, on GitHub and not, with each kind of bump.
pub(crate) fn outdated() -> Outdated {
    Outdated {
        formulae: vec![
            Package {
                name: "bat".into(),
                installed: "0.26.1".into(),
                latest: "0.27.0".into(),
                bump: Some(Bump::Minor),
                releases_page: Some("https://github.com/sharkdp/bat/releases".into()),
            },
            Package {
                name: "git".into(),
                installed: "2.56.0".into(),
                latest: "2.56.1".into(),
                bump: Some(Bump::Patch),
                releases_page: None,
            },
        ],
        casks: vec![
            Package {
                name: "codex".into(),
                installed: "0.172.0".into(),
                latest: "0.173.0".into(),
                bump: Some(Bump::Minor),
                releases_page: Some("https://github.com/openai/codex/releases".into()),
            },
            Package {
                name: "sbx".into(),
                installed: "0.54.1".into(),
                latest: "1.0.0".into(),
                bump: Some(Bump::Major),
                releases_page: Some("https://github.com/docker/sbx-releases/releases".into()),
            },
        ],
    }
}

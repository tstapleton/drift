//! The whole `repos` check, fetch included, against local remotes.

mod common;

use common::Fixture;
use drift::filter::Pattern;
use drift::repos::check;
use drift::status::{RepoReport, State};

fn run(fx: &Fixture) -> Vec<RepoReport> {
    check(&fx.git_cli(), &[fx.root()], &[], &[], 4).unwrap()
}

fn states(report: &RepoReport, branch: &str) -> Vec<State> {
    let worktree = report
        .worktrees
        .iter()
        .find(|w| w.branch.as_deref() == Some(branch));
    assert!(worktree.is_some(), "no worktree on {branch}");
    worktree.unwrap().status.as_ref().unwrap().states.clone()
}

#[test]
fn fetch_brings_in_commits_pushed_from_another_machine() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    fx.clone(&remote, "o", "r");
    let other = fx.other_machine(&remote, "laptop");
    fx.commit(&other, "c.txt", "c", "from the laptop");
    fx.git(&other, &["push", "--quiet"]);

    let reports = run(&fx);

    assert_eq!(reports[0].fetch_error, None);
    assert_eq!(states(&reports[0], "main"), [State::Behind]);
}

#[test]
fn fetch_prunes_deleted_upstream_branches() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let repo = fx.bare(&remote, "o", "r");
    let feat = fx.add_worktree(&repo, "feat");
    fx.git(&feat, &["push", "--quiet", "-u", "origin", "feat"]);
    // Merged and deleted on the remote by someone else.
    let other = fx.other_machine(&remote, "laptop");
    fx.git(&other, &["push", "--quiet", "origin", "--delete", "feat"]);

    let reports = run(&fx);

    assert_eq!(states(&reports[0], "feat"), [State::UpstreamGone]);
}

#[test]
fn fetch_keeps_local_tags_even_when_prune_tags_is_configured() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    fx.git(&clone, &["config", "fetch.pruneTags", "true"]);
    fx.git(&clone, &["tag", "local-only"]);

    run(&fx);

    assert_eq!(fx.git(&clone, &["tag", "--list"]).trim(), "local-only");
}

#[test]
fn fetch_writes_no_fetch_head() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    let fetch_head = clone.join(".git").join("FETCH_HEAD");
    assert!(!fetch_head.exists());

    run(&fx);

    assert!(!fetch_head.exists());
}

#[test]
fn failed_fetch_marks_the_repo_and_the_run_carries_on() {
    let fx = Fixture::new();
    let gone = fx.remote("gone");
    let fine = fx.remote("fine");
    let broken = fx.clone(&gone, "o", "broken");
    fx.clone(&fine, "o", "fine");
    fx.commit(&broken, "a.txt", "a", "local work");
    std::fs::remove_dir_all(&gone).unwrap();

    let reports = run(&fx);

    let names: Vec<&str> = reports.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["broken", "fine"]);

    let reason = reports[0].fetch_error.as_deref().unwrap_or_default();
    assert!(
        reason.contains("does not appear to be a git repository"),
        "reason: {reason}"
    );
    // Status still comes from the refs already on disk.
    assert_eq!(states(&reports[0], "main"), [State::Unpushed]);

    assert_eq!(reports[1].fetch_error, None);
    assert_eq!(states(&reports[1], "main"), [State::Clean]);
}

#[test]
fn many_repos_come_back_in_discovery_order() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let mut expected = Vec::new();
    for owner in ["b", "a"] {
        for repo in ["z", "m", "c", "x", "d"] {
            fx.clone(&remote, owner, repo);
        }
    }
    for owner in ["a", "b"] {
        for repo in ["c", "d", "m", "x", "z"] {
            expected.push(format!("{owner}/{repo}"));
        }
    }

    let reports = run(&fx);

    let names: Vec<String> = reports
        .iter()
        .map(|r| format!("{}/{}", r.owner, r.name))
        .collect();
    assert_eq!(names, expected);
}

#[test]
fn filters_select_repos_before_fetching() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    fx.clone(&remote, "tstapleton", "dotfiles");
    fx.clone(&remote, "tstapleton", "notes");
    fx.clone(&remote, "acme", "dotfiles");
    let skipped = fx.clone(&remote, "acme", "api");
    let before = fx.git(&skipped, &["for-each-ref", "refs/remotes"]);
    let other = fx.other_machine(&remote, "laptop");
    fx.commit(&other, "x", "x", "new on remote");
    fx.git(&other, &["push", "--quiet"]);

    let names = |filters: &[&str]| -> Vec<String> {
        let patterns: Vec<Pattern> = filters.iter().map(|f| Pattern::parse(f).unwrap()).collect();
        check(&fx.git_cli(), &[fx.root()], &patterns, &[], 4)
            .unwrap()
            .iter()
            .map(|r| format!("{}/{}", r.owner, r.name))
            .collect()
    };

    assert_eq!(
        names(&["tstapleton"]),
        ["tstapleton/dotfiles", "tstapleton/notes"]
    );
    assert_eq!(
        names(&["dotfiles"]),
        ["acme/dotfiles", "tstapleton/dotfiles"]
    );
    assert_eq!(
        names(&["acme/dotfiles", "notes"]),
        ["acme/dotfiles", "tstapleton/notes"]
    );
    // acme/api was never selected, so never fetched: its origin/main still
    // points at the old commit.
    assert_eq!(fx.git(&skipped, &["for-each-ref", "refs/remotes"]), before);
}

#[test]
fn a_filter_that_matches_nothing_is_an_error() {
    let fx = Fixture::new();
    fx.clone(&fx.remote("r"), "tstapleton", "dotfiles");
    let patterns = [
        Pattern::parse("dotfiles").unwrap(),
        Pattern::parse("dotfles").unwrap(),
        Pattern::parse("x/y").unwrap(),
    ];

    let err = check(&fx.git_cli(), &[fx.root()], &patterns, &[], 4).unwrap_err();

    assert_eq!(err.to_string(), "no repo matches dotfles, x/y");
}

#[test]
fn excluded_repos_are_skipped_before_filters_and_fetch() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    fx.clone(&remote, "tstapleton", "dotfiles");
    fx.clone(&remote, "someowner", "archived-repo");
    fx.clone(&remote, "someowner", "live");
    let exclude = [Pattern::parse("someowner/archived-repo").unwrap()];

    let reports = check(&fx.git_cli(), &[fx.root()], &[], &exclude, 4).unwrap();
    let names: Vec<String> = reports
        .iter()
        .map(|r| format!("{}/{}", r.owner, r.name))
        .collect();
    assert_eq!(names, ["someowner/live", "tstapleton/dotfiles"]);

    // An excluded repo can't be selected by a filter either.
    let filters = [Pattern::parse("archived-repo").unwrap()];
    let err = check(&fx.git_cli(), &[fx.root()], &filters, &exclude, 4).unwrap_err();
    assert_eq!(err.to_string(), "no repo matches archived-repo");
}

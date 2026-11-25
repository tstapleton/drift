//! Worktree status against real repos, one test per state in the spec.

mod common;

use std::path::Path;

use common::Fixture;
use drift::discovery::discover;
use drift::status::{RepoReport, State, WorktreeReport, WorktreeStatus, repo_status};

fn reports(fx: &Fixture) -> Vec<RepoReport> {
    let git = fx.git_cli();
    discover(&git, &[fx.root()], 4)
        .unwrap()
        .into_iter()
        .map(|repo| repo_status(&git, &repo).unwrap())
        .collect()
}

/// The report for the worktree whose directory is `path`.
fn worktree(fx: &Fixture, path: &Path) -> WorktreeReport {
    let want = std::fs::canonicalize(path).unwrap();
    let found = reports(fx)
        .into_iter()
        .flat_map(|r| r.worktrees)
        .find(|w| std::fs::canonicalize(&w.path).is_ok_and(|p| p == want));
    assert!(found.is_some(), "no worktree at {}", path.display());
    found.unwrap()
}

fn status(fx: &Fixture, path: &Path) -> WorktreeStatus {
    worktree(fx, path).status.unwrap()
}

fn subjects(status: &WorktreeStatus) -> Vec<&str> {
    status.unpushed.iter().map(|c| c.subject.as_str()).collect()
}

#[test]
fn clean() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");

    let s = status(&fx, &clone);

    assert_eq!(s.states, [State::Clean]);
    assert_eq!(s.upstream.as_deref(), Some("origin/main"));
    assert!(s.unpushed.is_empty() && s.untracked.is_empty());
    assert_eq!(s.behind, 0);
}

#[test]
fn uncommitted_unstaged_and_staged() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let unstaged = fx.clone(&remote, "o", "unstaged");
    let staged = fx.clone(&remote, "o", "staged");
    std::fs::write(unstaged.join("README.md"), "changed\n").unwrap();
    std::fs::write(staged.join("new.txt"), "new\n").unwrap();
    fx.git(&staged, &["add", "new.txt"]);

    assert_eq!(status(&fx, &unstaged).states, [State::Uncommitted]);
    assert_eq!(status(&fx, &staged).states, [State::Uncommitted]);
}

#[test]
fn untracked_lists_file_names_but_not_ignored_files() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    fx.commit(&clone, ".gitignore", "*.log\n", "ignore logs");
    fx.git(&clone, &["push", "--quiet"]);
    std::fs::write(clone.join("ré sumé.md"), "x").unwrap();
    std::fs::write(clone.join("debug.log"), "x").unwrap();
    std::fs::create_dir(clone.join("notes")).unwrap();
    std::fs::write(clone.join("notes").join("a.md"), "x").unwrap();

    let s = status(&fx, &clone);

    assert_eq!(s.states, [State::Untracked]);
    assert_eq!(s.untracked, ["notes/", "ré sumé.md"]);
}

#[test]
fn unpushed_lists_commits_newest_first() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    let first = fx.commit(&clone, "a.txt", "a", "first");
    fx.commit(&clone, "b.txt", "b", "second");

    let s = status(&fx, &clone);

    assert_eq!(s.states, [State::Unpushed]);
    assert_eq!(subjects(&s), ["second", "first"]);
    assert_eq!(s.unpushed[1].hash, first);
}

#[test]
fn behind_after_another_machine_pushes() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let clone = fx.clone(&remote, "o", "r");
    let other = fx.other_machine(&remote, "laptop");
    fx.commit(&other, "c.txt", "c", "from the laptop");
    fx.git(&other, &["push", "--quiet"]);
    fx.git(&clone, &["fetch", "--quiet"]);

    let s = status(&fx, &clone);

    assert_eq!(s.states, [State::Behind]);
    assert_eq!(s.behind, 1);
}

#[test]
fn unpushed_and_behind_together() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let clone = fx.clone(&remote, "o", "r");
    let other = fx.other_machine(&remote, "laptop");
    fx.commit(&other, "c.txt", "c", "theirs");
    fx.git(&other, &["push", "--quiet"]);
    fx.commit(&clone, "d.txt", "d", "mine");
    fx.git(&clone, &["fetch", "--quiet"]);

    let s = status(&fx, &clone);

    assert_eq!(s.states, [State::Unpushed, State::Behind]);
    assert_eq!(subjects(&s), ["mine"]);
}

#[test]
fn upstream_gone_counts_unpushed_against_the_default_branch() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    fx.git(&clone, &["switch", "--quiet", "-c", "feat"]);
    fx.commit(&clone, "f1.txt", "1", "feat one");
    fx.commit(&clone, "f2.txt", "2", "feat two");
    fx.git(&clone, &["push", "--quiet", "-u", "origin", "feat"]);
    fx.git(&clone, &["push", "--quiet", "origin", "--delete", "feat"]);
    fx.git(&clone, &["fetch", "--quiet", "--prune"]);

    let s = status(&fx, &clone);

    assert_eq!(s.states, [State::Unpushed, State::UpstreamGone]);
    assert_eq!(subjects(&s), ["feat two", "feat one"]);
}

#[test]
fn no_upstream_without_and_with_commits() {
    let fx = Fixture::new();
    let repo = fx.bare(&fx.remote("r"), "o", "r");
    let fresh = fx.add_worktree(&repo, "fresh");
    let worked = fx.add_worktree(&repo, "worked");
    fx.commit(&worked, "w.txt", "w", "work in progress");

    assert_eq!(status(&fx, &fresh).states, [State::NoUpstream]);
    let s = status(&fx, &worked);
    assert_eq!(s.states, [State::Unpushed, State::NoUpstream]);
    assert_eq!(subjects(&s), ["work in progress"]);
}

#[test]
fn detached_without_and_with_commits() {
    let fx = Fixture::new();
    let repo = fx.bare(&fx.remote("r"), "o", "r");
    for name in ["spike", "spike-work"] {
        fx.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                name,
                "origin/main",
            ],
        );
    }
    fx.commit(&repo.join("spike-work"), "s.txt", "s", "detached work");

    assert_eq!(status(&fx, &repo.join("spike")).states, [State::Detached]);
    let s = status(&fx, &repo.join("spike-work"));
    assert_eq!(s.states, [State::Unpushed, State::Detached]);
    assert_eq!(subjects(&s), ["detached work"]);
}

/// A clone whose `main` and `other` branches both change README.md.
fn diverged(fx: &Fixture) -> std::path::PathBuf {
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    fx.git(&clone, &["switch", "--quiet", "-c", "other"]);
    fx.commit(&clone, "README.md", "theirs\n", "theirs");
    fx.git(&clone, &["switch", "--quiet", "main"]);
    fx.commit(&clone, "README.md", "ours\n", "ours");
    clone
}

#[test]
fn conflict_from_unmerged_paths() {
    let fx = Fixture::new();
    let clone = diverged(&fx);
    assert!(!fx.try_git(&clone, &["merge", "--quiet", "other"]));

    let s = status(&fx, &clone);

    assert_eq!(s.states.first(), Some(&State::Conflict));
}

#[test]
fn conflict_while_merge_in_progress_even_after_resolving() {
    let fx = Fixture::new();
    let clone = diverged(&fx);
    assert!(!fx.try_git(&clone, &["merge", "--quiet", "other"]));
    std::fs::write(clone.join("README.md"), "both\n").unwrap();
    fx.git(&clone, &["add", "README.md"]);

    let s = status(&fx, &clone);

    assert_eq!(s.states.first(), Some(&State::Conflict));
}

#[test]
fn conflict_while_rebase_in_progress_even_after_resolving() {
    let fx = Fixture::new();
    let clone = diverged(&fx);
    assert!(!fx.try_git(&clone, &["rebase", "--quiet", "other"]));
    std::fs::write(clone.join("README.md"), "both\n").unwrap();
    fx.git(&clone, &["add", "README.md"]);

    let s = status(&fx, &clone);

    assert_eq!(s.states.first(), Some(&State::Conflict));
}

#[test]
fn stash_count_belongs_to_the_repo() {
    let fx = Fixture::new();
    let repo = fx.bare(&fx.remote("r"), "o", "r");
    let zed = fx.add_worktree(&repo, "zed");
    for (dir, text) in [(repo.join("main"), "a"), (zed.clone(), "b")] {
        std::fs::write(dir.join("README.md"), text).unwrap();
        fx.git(&dir, &["stash", "--quiet"]);
    }

    let all = reports(&fx);

    assert_eq!(all[0].stash_count, 2);
    // Stashing left nothing uncommitted in either worktree.
    for w in &all[0].worktrees {
        let states = &w.status.as_ref().unwrap().states;
        assert!(!states.contains(&State::Uncommitted), "{states:?}");
    }
}

#[test]
fn no_stashes_is_zero() {
    let fx = Fixture::new();
    fx.clone(&fx.remote("r"), "o", "r");
    assert_eq!(reports(&fx)[0].stash_count, 0);
}

#[test]
fn worktree_whose_directory_is_gone_has_no_status() {
    let fx = Fixture::new();
    let repo = fx.bare(&fx.remote("r"), "o", "r");
    let gone = fx.add_worktree(&repo, "gone");
    std::fs::remove_dir_all(&gone).unwrap();

    let report = reports(&fx).remove(0);
    let entry = report
        .worktrees
        .iter()
        .find(|w| w.branch.as_deref() == Some("gone"))
        .unwrap();

    assert_eq!(entry.status, None);
}

#[test]
fn last_commit_time_is_the_head_committer_time() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    fx.commit(&clone, "a.txt", "a", "a");
    let expected: i64 = fx
        .git(&clone, &["log", "-1", "--format=%ct"])
        .trim()
        .parse()
        .unwrap();

    assert_eq!(status(&fx, &clone).last_commit, Some(expected));
}

#[test]
fn several_states_at_once() {
    let fx = Fixture::new();
    let repo = fx.bare(&fx.remote("r"), "o", "r");
    let zed = fx.add_worktree(&repo, "zed");
    fx.commit(&zed, "z.txt", "z", "zed work");
    std::fs::write(zed.join("README.md"), "edited\n").unwrap();
    std::fs::write(zed.join("scratch.md"), "x").unwrap();

    let s = status(&fx, &zed);

    assert_eq!(
        s.states,
        [
            State::Uncommitted,
            State::Untracked,
            State::Unpushed,
            State::NoUpstream
        ]
    );
}

#[test]
fn no_upstream_and_default_branch_not_on_origin_lists_nothing_unpushed() {
    let fx = Fixture::new();
    let repo = fx.bare_flat(&fx.remote_on("r", "trunk"), "o", "r");
    // The default branch comes from the bare repo's HEAD and has no
    // origin counterpart, so there is nothing to count against.
    fx.git(&repo, &["remote", "set-head", "origin", "--delete"]);
    fx.git(&repo, &["branch", "--quiet", "local-only", "trunk"]);
    fx.git(&repo, &["symbolic-ref", "HEAD", "refs/heads/local-only"]);
    let zed = fx.add_worktree_from(&repo, "zed", "origin/trunk");
    fx.commit(&zed, "z.txt", "z", "zed work");

    let s = status(&fx, &zed);

    assert_eq!(s.states, [State::NoUpstream]);
    assert_eq!(subjects(&s), Vec::<&str>::new());
}

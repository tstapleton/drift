//! The git layer against real repos built by the fixture helper.

mod common;

use common::Fixture;
use drift::git::{Git, GitError};

#[test]
fn normal_clone_is_not_bare() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let clone = fx.clone(&remote, "tstapleton", "dotfiles");

    assert!(!fx.git_cli().is_bare_repository(&clone).unwrap());
}

#[test]
fn bare_repo_is_bare_and_its_worktrees_are_not() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let bare = fx.bare(&remote, "tstapleton", "dotfiles");
    let zed = fx.add_worktree(&bare, "zed");
    let git = fx.git_cli();

    assert!(git.is_bare_repository(&bare).unwrap());
    assert!(!git.is_bare_repository(&bare.join("main")).unwrap());
    assert!(!git.is_bare_repository(&zed).unwrap());
}

#[test]
fn directory_outside_a_repo_is_a_failed_error() {
    let fx = Fixture::new();
    let plain = fx.root().join("owner").join("not-a-repo");
    std::fs::create_dir_all(&plain).unwrap();

    let err = fx.git_cli().is_bare_repository(&plain).unwrap_err();

    assert!(
        matches!(&err, GitError::Failed { stderr, .. } if stderr.contains("not a git repository")),
        "expected GitError::Failed about a missing repo, got {err:?}"
    );
    let message = err.to_string();
    assert!(
        message.contains("git rev-parse --is-bare-repository") && message.contains("not-a-repo"),
        "message: {message}"
    );
}

#[test]
fn fixture_bare_repo_has_tracking_main_and_untracked_feature_worktree() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let bare = fx.bare(&remote, "tstapleton", "dotfiles");
    let zed = fx.add_worktree(&bare, "zed");

    let worktrees = fx.git(&bare, &["worktree", "list", "--porcelain"]);
    assert!(
        worktrees.contains("\nbranch refs/heads/main\n"),
        "{worktrees}"
    );
    assert!(
        worktrees.contains("\nbranch refs/heads/zed\n"),
        "{worktrees}"
    );

    let main_upstream = fx.git(
        &bare.join("main"),
        &["rev-parse", "--abbrev-ref", "@{upstream}"],
    );
    assert_eq!(main_upstream.trim(), "origin/main");

    let zed_upstream = fx.git(
        &zed,
        &["for-each-ref", "--format=%(upstream)", "refs/heads/zed"],
    );
    assert_eq!(zed_upstream.trim(), "");
}

#[test]
fn fixture_commits_reach_the_remote_through_push() {
    let fx = Fixture::new();
    let remote = fx.remote("notes");
    let clone = fx.clone(&remote, "tstapleton", "notes");

    let sha = fx.commit(&clone, "todo.md", "- write tests\n", "add todo");
    fx.git(&clone, &["push", "--quiet", "origin", "main"]);

    assert_eq!(fx.git(&remote, &["rev-parse", "main"]).trim(), sha);
}

#[test]
fn fixture_ignores_the_users_global_git_config() {
    let fx = Fixture::new();
    let name = fx.git(&fx.root(), &["config", "--global", "user.name"]);
    assert_eq!(name.trim(), "Drift Test");
}

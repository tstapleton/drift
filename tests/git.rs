//! The git layer against real repos built by the fixture helper.

mod common;

use std::path::Path;

use common::Fixture;
use drift::git::{DefaultBranch, Git, GitError};

fn canonical(path: &Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap()
}

#[test]
fn probe_normal_clone() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let clone = fx.clone(&remote, "tstapleton", "dotfiles");

    let probe = fx.git_cli().probe(&clone).unwrap().unwrap();

    assert!(!probe.bare);
    assert_eq!(canonical(&probe.git_dir), canonical(&clone.join(".git")));
    assert_eq!(probe.git_dir, probe.common_dir);
}

#[test]
fn probe_worktrunk_bare_repo_and_its_worktree() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let repo = fx.bare(&remote, "tstapleton", "dotfiles");
    let git = fx.git_cli();

    let bare = git.probe(&repo).unwrap().unwrap();
    assert!(bare.bare);
    assert_eq!(canonical(&bare.git_dir), canonical(&repo.join(".git")));

    let main = git.probe(&repo.join("main")).unwrap().unwrap();
    assert!(!main.bare);
    assert_ne!(main.git_dir, main.common_dir);
    assert_eq!(canonical(&main.common_dir), canonical(&repo.join(".git")));
}

#[test]
fn probe_flat_bare_repo() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let repo = fx.bare_flat(&remote, "tstapleton", "dotfiles");

    let probe = fx.git_cli().probe(&repo).unwrap().unwrap();

    assert!(probe.bare);
    assert_eq!(canonical(&probe.git_dir), canonical(&repo));
}

#[test]
fn probe_directory_outside_a_repo_is_none() {
    let fx = Fixture::new();
    let plain = fx.root().join("owner").join("not-a-repo");
    std::fs::create_dir_all(&plain).unwrap();

    assert_eq!(fx.git_cli().probe(&plain).unwrap(), None);
}

#[test]
fn git_failure_is_a_failed_error_with_the_command_and_directory() {
    let fx = Fixture::new();
    let plain = fx.root().join("owner").join("not-a-repo");
    std::fs::create_dir_all(&plain).unwrap();

    let err = fx.git_cli().worktrees(&plain).unwrap_err();

    assert!(
        matches!(&err, GitError::Failed { stderr, .. } if stderr.contains("not a git repository")),
        "expected GitError::Failed about a missing repo, got {err:?}"
    );
    let message = err.to_string();
    assert!(
        message.contains("git worktree list --porcelain -z") && message.contains("not-a-repo"),
        "message: {message}"
    );
}

#[test]
fn worktrees_of_a_bare_repo() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let repo = fx.bare(&remote, "tstapleton", "dotfiles");
    let zed = fx.add_worktree(&repo, "zed");

    let worktrees = fx.git_cli().worktrees(&repo).unwrap();

    let summary: Vec<(bool, Option<&str>)> = worktrees
        .iter()
        .map(|w| (w.bare, w.branch.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [(true, None), (false, Some("main")), (false, Some("zed"))]
    );
    assert_eq!(canonical(&worktrees[2].path), canonical(&zed));
    assert!(worktrees[1].head.as_ref().is_some_and(|h| h.len() == 40));
}

fn default(name: &str, on_origin: bool) -> DefaultBranch {
    DefaultBranch {
        name: name.into(),
        on_origin,
    }
}

#[test]
fn default_branch_comes_from_origin_head() {
    let fx = Fixture::new();
    let remote = fx.remote_on("svc", "trunk");
    let clone = fx.clone(&remote, "work", "svc");

    assert_eq!(
        fx.git_cli().default_branch(&clone, false).unwrap(),
        Some(default("trunk", true))
    );
}

#[test]
fn default_branch_of_flat_bare_repo_comes_from_its_head() {
    let fx = Fixture::new();
    let remote = fx.remote_on("svc", "trunk");
    let repo = fx.bare_flat(&remote, "work", "svc");
    // git 2.48+ creates origin/HEAD on fetch; remove it so that, with no
    // origin/main or origin/master either, only the bare repo's HEAD can tell.
    fx.git(&repo, &["remote", "set-head", "origin", "--delete"]);
    assert_eq!(
        fx.git(&repo, &["for-each-ref", "refs/remotes/origin/HEAD"]),
        ""
    );

    assert_eq!(
        fx.git_cli().default_branch(&repo, true).unwrap(),
        Some(default("trunk", true))
    );
}

#[test]
fn default_branch_from_bare_head_that_is_not_on_origin() {
    let fx = Fixture::new();
    let remote = fx.remote_on("svc", "trunk");
    let repo = fx.bare_flat(&remote, "work", "svc");
    fx.git(&repo, &["remote", "set-head", "origin", "--delete"]);
    fx.git(&repo, &["branch", "--quiet", "local-only", "trunk"]);
    fx.git(&repo, &["symbolic-ref", "HEAD", "refs/heads/local-only"]);

    assert_eq!(
        fx.git_cli().default_branch(&repo, true).unwrap(),
        Some(default("local-only", false))
    );
}

#[test]
fn default_branch_falls_back_to_origin_main_then_unknown() {
    let fx = Fixture::new();
    let main_remote = fx.remote("a");
    let with_main = fx.clone(&main_remote, "o", "a");
    fx.git(&with_main, &["remote", "set-head", "origin", "--delete"]);

    let trunk_remote = fx.remote_on("b", "trunk");
    let with_trunk = fx.clone(&trunk_remote, "o", "b");
    fx.git(&with_trunk, &["remote", "set-head", "origin", "--delete"]);

    let git = fx.git_cli();
    assert_eq!(
        git.default_branch(&with_main, false).unwrap(),
        Some(default("main", true))
    );
    assert_eq!(git.default_branch(&with_trunk, false).unwrap(), None);
}

#[test]
fn fixture_bare_repo_has_tracking_main_and_untracked_feature_worktree() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let repo = fx.bare(&remote, "tstapleton", "dotfiles");
    let zed = fx.add_worktree(&repo, "zed");

    let main_upstream = fx.git(
        &repo.join("main"),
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

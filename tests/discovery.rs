//! Discovery against real directory trees built by the fixture helper.

mod common;

use std::path::{Path, PathBuf};

use common::Fixture;
use drift::discovery::{DiscoveryError, Repo, RepoKind, discover};

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap()
}

fn names(repos: &[Repo]) -> Vec<String> {
    repos
        .iter()
        .map(|r| format!("{}/{}", r.owner, r.name))
        .collect()
}

fn branches(repo: &Repo) -> Vec<Option<&str>> {
    repo.worktrees.iter().map(|w| w.branch.as_deref()).collect()
}

#[test]
fn finds_clones_and_both_bare_layouts_sorted_by_owner_and_name() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    fx.bare(&remote, "zoe", "worktrunk");
    fx.clone(&remote, "amy", "plain");
    fx.bare_flat(&remote, "amy", "flat");

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    assert_eq!(names(&repos), ["amy/flat", "amy/plain", "zoe/worktrunk"]);
    let kinds: Vec<RepoKind> = repos.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, [RepoKind::Bare, RepoKind::Clone, RepoKind::Bare]);
    assert_eq!(repos[1].path, fx.root().join("amy").join("plain"));
}

#[test]
fn skips_plain_directories_files_and_deeper_repos() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let root = fx.root();
    std::fs::create_dir_all(root.join("o").join("empty")).unwrap();
    std::fs::write(root.join("o").join("notes.txt"), "hi").unwrap();
    std::fs::write(root.join("README"), "hi").unwrap();
    // Three levels down: too deep.
    let deep = root.join("o").join("group");
    std::fs::create_dir_all(&deep).unwrap();
    fx.git(
        &deep,
        &["clone", "--quiet", common::path_str(&remote), "deep"],
    );

    let repos = discover(&fx.git_cli(), &[root], 4).unwrap();

    assert_eq!(names(&repos), Vec::<String>::new());
}

#[test]
fn skips_directories_inside_a_parent_repo() {
    let fx = Fixture::new();
    // The owner directory is itself a repo; its subdirectories are not repos.
    let owner = fx.root().join("o");
    std::fs::create_dir_all(owner.join("sub")).unwrap();
    fx.git(&owner, &["init", "--quiet"]);

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    assert_eq!(names(&repos), Vec::<String>::new());
}

#[test]
fn sibling_worktree_of_a_clone_is_listed_under_the_clone_not_as_a_repo() {
    let fx = Fixture::new();
    let remote = fx.remote("plain");
    let clone = fx.clone(&remote, "o", "plain");
    let sibling = fx.sibling_worktree(&clone, "feat");

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    assert_eq!(names(&repos), ["o/plain"]);
    assert_eq!(branches(&repos[0]), [Some("main"), Some("feat")]);
    assert_eq!(canonical(&repos[0].worktrees[0].path), canonical(&clone));
    assert_eq!(canonical(&repos[0].worktrees[1].path), canonical(&sibling));
}

#[test]
fn bare_repo_lists_working_worktrees_only_sorted_by_path() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let repo = fx.bare(&remote, "tstapleton", "dotfiles");
    fx.add_worktree(&repo, "zed");
    fx.add_worktree(&repo, "alpha");

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    assert_eq!(names(&repos), ["tstapleton/dotfiles"]);
    assert_eq!(
        branches(&repos[0]),
        [Some("alpha"), Some("main"), Some("zed")]
    );
    assert!(repos[0].worktrees.iter().all(|w| !w.bare));
}

#[test]
fn default_branch_for_each_layout() {
    let fx = Fixture::new();
    let trunk = fx.remote_on("svc", "trunk");
    let main = fx.remote("dotfiles");
    fx.clone(&trunk, "o", "svc");
    fx.bare(&main, "o", "worktrunk");
    fx.bare_flat(&main, "o", "flat");

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    let defaults: Vec<(String, Option<&str>)> = repos
        .iter()
        .map(|r| {
            (
                r.name.clone(),
                r.default_branch.as_ref().map(|d| d.name.as_str()),
            )
        })
        .collect();
    assert_eq!(
        defaults,
        [
            ("flat".to_owned(), Some("main")),
            ("svc".to_owned(), Some("trunk")),
            ("worktrunk".to_owned(), Some("main")),
        ]
    );
}

#[test]
fn detached_worktree_is_listed() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let repo = fx.bare(&remote, "o", "r");
    fx.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            "spike",
            "origin/main",
        ],
    );

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    let spike = repos[0]
        .worktrees
        .iter()
        .find(|w| w.path.ends_with("spike"))
        .unwrap();
    assert!(spike.detached);
    assert_eq!(spike.branch, None);
}

#[test]
fn worktree_whose_directory_is_gone_is_reported_as_prunable() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let repo = fx.bare(&remote, "o", "r");
    let gone = fx.add_worktree(&repo, "gone");
    std::fs::remove_dir_all(&gone).unwrap();

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    let entry = repos[0]
        .worktrees
        .iter()
        .find(|w| w.branch.as_deref() == Some("gone"))
        .unwrap();
    assert!(entry.prunable.is_some(), "{entry:?}");
}

#[test]
fn unicode_and_spaces_in_names() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let repo = fx.bare(&remote, "zoë", "my repo");
    fx.add_worktree(&repo, "café");

    let repos = discover(&fx.git_cli(), &[fx.root()], 4).unwrap();

    assert_eq!(names(&repos), ["zoë/my repo"]);
    assert!(
        repos[0]
            .worktrees
            .iter()
            .any(|w| w.path.ends_with("café") && w.branch.as_deref() == Some("café"))
    );
}

#[test]
fn several_roots_are_scanned_in_order() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    fx.clone(&remote, "b", "first");
    let second_root = fx.root().join("b").join("first").join("..").join("..");
    // Same root twice is scanned twice; a second distinct root is below.
    let other = tempfile::tempdir().unwrap();
    let other_root = other.path().to_path_buf();
    std::fs::create_dir_all(other_root.join("a")).unwrap();
    fx.git(
        &other_root.join("a"),
        &["clone", "--quiet", common::path_str(&remote), "second"],
    );

    let repos = discover(&fx.git_cli(), &[second_root, other_root], 4).unwrap();

    assert_eq!(names(&repos), ["b/first", "a/second"]);
}

#[test]
fn missing_root_is_an_error_naming_it() {
    let fx = Fixture::new();
    let missing = fx.root().join("nope");

    let err = discover(&fx.git_cli(), std::slice::from_ref(&missing), 4).unwrap_err();

    assert!(matches!(&err, DiscoveryError::Io { path, .. } if *path == missing));
    assert!(err.to_string().contains("nope"), "{err}");
}

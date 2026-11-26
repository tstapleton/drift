//! Builds real git repos in a temp directory for integration tests.
//!
//! Layout inside the temp dir:
//!
//! ```text
//! code/<owner>/<repo>    what drift scans: normal clones and bare repos
//! remotes/<name>.git     local bare repos that stand in for GitHub
//! scratch/               throwaway clones used to seed and change remotes
//! gitconfig              the only git config the tests see
//! ```

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test binary compiles this module and uses a different subset of it"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use drift::git::GitCli;
use tempfile::TempDir;

const GITCONFIG: &str = "\
[user]
\tname = Drift Test
\temail = drift@example.com
[init]
\tdefaultBranch = main
[commit]
\tgpgsign = false
[tag]
\tgpgsign = false
[advice]
\tdetachedHead = false
";

#[derive(Debug)]
pub struct Fixture {
    dir: TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("drift-test-")
            .tempdir()
            .unwrap();
        for sub in ["code", "remotes", "scratch"] {
            std::fs::create_dir(dir.path().join(sub)).unwrap();
        }
        std::fs::write(dir.path().join("gitconfig"), GITCONFIG).unwrap();
        Self { dir }
    }

    /// The directory drift scans.
    pub fn root(&self) -> PathBuf {
        self.dir.path().join("code")
    }

    /// A home directory whose `code` directory is [`Fixture::root`], for
    /// running the drift binary with `HOME` pointed here.
    pub fn home(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    /// The environment that isolates git from the user's own config.
    pub fn env(&self) -> [(&'static str, PathBuf); 2] {
        [
            ("GIT_CONFIG_GLOBAL", self.dir.path().join("gitconfig")),
            ("GIT_CONFIG_NOSYSTEM", PathBuf::from("1")),
        ]
    }

    /// drift's git runner, pointed at the fixture's config instead of the
    /// user's.
    pub fn git_cli(&self) -> GitCli {
        self.env()
            .into_iter()
            .fold(GitCli::new(), |cli, (k, v)| cli.with_env(k, v))
    }

    /// Runs git in `dir` and returns stdout. Panics with stderr on failure.
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .envs(self.env())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {} in {} failed:\n{}",
            args.join(" "),
            dir.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Runs git in `dir` and reports whether it succeeded, for commands
    /// expected to fail (such as a conflicting merge).
    pub fn try_git(&self, dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .envs(self.env())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap()
            .status
            .success()
    }

    /// A clone of `remote` outside the scan root, standing in for another
    /// machine that pushes to the same remote.
    pub fn other_machine(&self, remote: &Path, name: &str) -> PathBuf {
        let dest = self.dir.path().join("scratch").join(name);
        self.git(
            self.dir.path(),
            &["clone", "--quiet", path_str(remote), path_str(&dest)],
        );
        dest
    }

    /// A bare "remote" with one commit on `main`.
    pub fn remote(&self, name: &str) -> PathBuf {
        self.remote_on(name, "main")
    }

    /// A bare "remote" with one commit on `branch`, which is its default
    /// branch (what a clone's `origin/HEAD` points to).
    pub fn remote_on(&self, name: &str, branch: &str) -> PathBuf {
        let remote = self.dir.path().join("remotes").join(format!("{name}.git"));
        self.git(
            self.dir.path(),
            &["init", "--bare", "-b", branch, path_str(&remote)],
        );

        let seed = self.dir.path().join("scratch").join(format!("seed-{name}"));
        self.git(self.dir.path(), &["init", "-b", branch, path_str(&seed)]);
        self.commit(&seed, "README.md", "seed\n", "initial commit");
        self.git(&seed, &["push", path_str(&remote), branch]);
        remote
    }

    /// A normal clone of `remote` at `root/<owner>/<repo>`.
    pub fn clone(&self, remote: &Path, owner: &str, repo: &str) -> PathBuf {
        let dest = self.repo_path(owner, repo);
        self.git(
            self.dir.path(),
            &["clone", "--quiet", path_str(remote), path_str(&dest)],
        );
        dest
    }

    /// worktrunk's bare layout at `root/<owner>/<repo>`: the bare repo in
    /// `<repo>/.git`, `origin/HEAD` set, and a worktree for the default
    /// branch at `<repo>/<branch>` that tracks `origin/<branch>`.
    /// <https://worktrunk.dev/tips-patterns/#bare-repository-layout>
    pub fn bare(&self, remote: &Path, owner: &str, repo: &str) -> PathBuf {
        let dest = self.repo_path(owner, repo);
        self.git(
            self.dir.path(),
            &[
                "clone",
                "--bare",
                path_str(remote),
                path_str(&dest.join(".git")),
            ],
        );
        self.fetch_remote_branches(&dest);
        self.git(&dest, &["remote", "set-head", "origin", "--auto"]);
        self.add_main_worktree(&dest);
        dest
    }

    /// The spec's original bare layout: the bare repo directly at
    /// `root/<owner>/<repo>` and a worktree for the default branch at
    /// `<repo>/<branch>` that tracks `origin/<branch>`. No explicit
    /// `set-head`, though git 2.48+ creates `origin/HEAD` on fetch anyway.
    pub fn bare_flat(&self, remote: &Path, owner: &str, repo: &str) -> PathBuf {
        let dest = self.repo_path(owner, repo);
        self.git(
            self.dir.path(),
            &["clone", "--bare", path_str(remote), path_str(&dest)],
        );
        self.fetch_remote_branches(&dest);
        self.add_main_worktree(&dest);
        dest
    }

    /// `clone --bare` sets no fetch refspec, so there are no remote-tracking
    /// branches until one is added and fetched.
    fn fetch_remote_branches(&self, bare: &Path) {
        self.git(
            bare,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        );
        self.git(bare, &["fetch", "--quiet", "origin"]);
    }

    /// A worktree for the remote's default branch (the bare repo's `HEAD`),
    /// named after the branch and tracking it on `origin`.
    fn add_main_worktree(&self, bare: &Path) {
        let output = self.git(bare, &["symbolic-ref", "--short", "HEAD"]);
        let branch = output.trim();
        self.git(bare, &["worktree", "add", "--quiet", branch, branch]);
        self.git(
            &bare.join(branch),
            &[
                "branch",
                "--quiet",
                &format!("--set-upstream-to=origin/{branch}"),
            ],
        );
    }

    /// A worktree of a normal clone placed beside it, the way worktrunk
    /// does by default: `root/<owner>/<repo>.<name>` on a new branch
    /// `<name>` with no upstream.
    pub fn sibling_worktree(&self, clone: &Path, name: &str) -> PathBuf {
        let mut dir_name = clone.file_name().unwrap().to_os_string();
        dir_name.push(format!(".{name}"));
        let dest = clone.with_file_name(dir_name);
        self.git(
            clone,
            &[
                "worktree",
                "add",
                "--quiet",
                "--no-track",
                "-b",
                name,
                path_str(&dest),
                "origin/main",
            ],
        );
        dest
    }

    /// A new worktree `<bare>/<name>` on a new branch `<name>` started from
    /// `origin/main`, with no upstream.
    pub fn add_worktree(&self, bare: &Path, name: &str) -> PathBuf {
        self.add_worktree_from(bare, name, "origin/main")
    }

    /// Like [`Fixture::add_worktree`], starting from `start` instead.
    pub fn add_worktree_from(&self, bare: &Path, name: &str, start: &str) -> PathBuf {
        self.git(
            bare,
            &[
                "worktree",
                "add",
                "--quiet",
                "--no-track",
                "-b",
                name,
                name,
                start,
            ],
        );
        bare.join(name)
    }

    /// Writes `file` in `worktree`, stages it, and commits. Returns the
    /// commit's full hash.
    pub fn commit(&self, worktree: &Path, file: &str, contents: &str, message: &str) -> String {
        let path = worktree.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, contents).unwrap();
        self.git(worktree, &["add", "--", file]);
        self.git(worktree, &["commit", "--quiet", "-m", message]);
        self.git(worktree, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    fn repo_path(&self, owner: &str, repo: &str) -> PathBuf {
        let owner_dir = self.root().join(owner);
        std::fs::create_dir_all(&owner_dir).unwrap();
        owner_dir.join(repo)
    }
}

/// Fixture paths are always UTF-8 temp paths.
pub fn path_str(path: &Path) -> &str {
    path.to_str().unwrap()
}

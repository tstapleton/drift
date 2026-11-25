//! Builds real git repos in a temp directory for integration tests.
//!
//! Layout inside the temp dir:
//!
//! ```text
//! root/<owner>/<repo>    what drift scans: normal clones and bare repos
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
        for sub in ["root", "remotes", "scratch"] {
            std::fs::create_dir(dir.path().join(sub)).unwrap();
        }
        std::fs::write(dir.path().join("gitconfig"), GITCONFIG).unwrap();
        Self { dir }
    }

    /// The directory drift scans.
    pub fn root(&self) -> PathBuf {
        self.dir.path().join("root")
    }

    fn env(&self) -> [(&'static str, PathBuf); 2] {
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

    /// A bare "remote" with one commit on `main`.
    pub fn remote(&self, name: &str) -> PathBuf {
        let remote = self.dir.path().join("remotes").join(format!("{name}.git"));
        self.git(self.dir.path(), &["init", "--bare", path_str(&remote)]);

        let seed = self.dir.path().join("scratch").join(format!("seed-{name}"));
        self.git(self.dir.path(), &["init", path_str(&seed)]);
        self.commit(&seed, "README.md", "seed\n", "initial commit");
        self.git(&seed, &["push", path_str(&remote), "main"]);
        remote
    }

    /// A normal clone of `remote` at `root/<owner>/<repo>`.
    pub fn clone(&self, remote: &Path, owner: &str, repo: &str) -> PathBuf {
        let dest = self.repo_path(owner, repo);
        self.git(
            self.dir.path(),
            &["clone", path_str(remote), path_str(&dest)],
        );
        dest
    }

    /// A bare clone of `remote` at `root/<owner>/<repo>`, set up the way a
    /// bare-repo-with-worktrees layout usually is, with a `main` worktree
    /// inside it that tracks `origin/main`.
    pub fn bare(&self, remote: &Path, owner: &str, repo: &str) -> PathBuf {
        let dest = self.repo_path(owner, repo);
        self.git(
            self.dir.path(),
            &["clone", "--bare", path_str(remote), path_str(&dest)],
        );
        // `clone --bare` sets no fetch refspec, so there are no
        // remote-tracking branches until we add one.
        self.git(
            &dest,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        );
        self.git(&dest, &["fetch", "origin"]);
        self.git(&dest, &["worktree", "add", "main", "main"]);
        self.git(
            &dest.join("main"),
            &["branch", "--set-upstream-to=origin/main"],
        );
        dest
    }

    /// A new worktree `<bare>/<name>` on a new branch `<name>` started from
    /// `origin/main`, with no upstream.
    pub fn add_worktree(&self, bare: &Path, name: &str) -> PathBuf {
        self.git(
            bare,
            &[
                "worktree",
                "add",
                "--no-track",
                "-b",
                name,
                name,
                "origin/main",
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

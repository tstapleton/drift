//! The only place drift runs `git`.
//!
//! Every git call goes through [`GitCli::output`], which sets up an
//! environment where git can never prompt and never writes to a repo as a
//! side effect. Callers use the typed methods on the [`Git`] trait, so a
//! library could replace a hot path later without touching them.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};

/// Variables that tell git which repo to use. drift picks the repo with `-C`,
/// so any inherited value (for example when run from a git hook) is removed.
const REPO_ENV_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// Typed access to the git operations drift needs. `Sync` so one runner
/// can be shared by the worker pool.
pub trait Git: Sync {
    /// What git thinks `dir` is. `None` when `dir` is not in a repository.
    ///
    /// # Errors
    ///
    /// Fails when git can't be run, fails for another reason (for example a
    /// repo owned by another user), or prints output drift doesn't expect.
    fn probe(&self, dir: &Path) -> Result<Option<RepoProbe>, GitError>;

    /// Every worktree of the repo at `repo`, in git's order: the main
    /// worktree (or the bare repo itself) first.
    ///
    /// # Errors
    ///
    /// Fails when git fails or prints output drift doesn't expect.
    fn worktrees(&self, repo: &Path) -> Result<Vec<WorktreeEntry>, GitError>;

    /// The repo's default branch, or `None` when it can't be told.
    /// See the Discovery section of `SPEC.md` for the order of checks.
    ///
    /// # Errors
    ///
    /// Fails when git fails or prints output drift doesn't expect.
    fn default_branch(&self, repo: &Path, bare: bool) -> Result<Option<DefaultBranch>, GitError>;

    /// The status of the worktree at `worktree`.
    ///
    /// # Errors
    ///
    /// Fails when git fails or prints output drift doesn't expect.
    fn status(&self, worktree: &Path) -> Result<StatusReport, GitError>;

    /// Whether a merge or rebase is in progress in `worktree`.
    ///
    /// # Errors
    ///
    /// Fails when git fails or prints output drift doesn't expect.
    fn operation_in_progress(&self, worktree: &Path) -> Result<bool, GitError>;

    /// The committer time of `HEAD`, in seconds since the Unix epoch.
    ///
    /// # Errors
    ///
    /// Fails when git fails (including when `HEAD` has no commits) or
    /// prints output drift doesn't expect.
    fn last_commit_time(&self, worktree: &Path) -> Result<i64, GitError>;

    /// Commits reachable from `HEAD` but not from `base`, newest first.
    /// `base` must exist; callers only pass `@{upstream}` when git has
    /// reported it, or `origin/<default>` when discovery saw it.
    ///
    /// # Errors
    ///
    /// Fails when git fails (including when `base` doesn't exist) or prints
    /// output drift doesn't expect.
    fn commits_since(&self, worktree: &Path, base: &str) -> Result<Vec<Commit>, GitError>;

    /// Fetches from the remote with `--prune`, so deleted upstream branches
    /// show up. The only git command drift runs that changes anything, and
    /// it only changes remote-tracking refs: local tags are kept, no
    /// `FETCH_HEAD` is written, and no background maintenance starts.
    ///
    /// # Errors
    ///
    /// Fails when the fetch fails (offline, auth, missing remote).
    fn fetch(&self, repo: &Path) -> Result<(), GitError>;

    /// How many stashes the repo at `repo` has.
    ///
    /// # Errors
    ///
    /// Fails when git fails or prints output drift doesn't expect.
    fn stash_count(&self, repo: &Path) -> Result<usize, GitError>;
}

/// The answer to `git rev-parse --is-bare-repository --git-dir --git-common-dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoProbe {
    pub bare: bool,
    /// The git dir of this directory. For a linked worktree this is
    /// `<common>/worktrees/<name>`.
    pub git_dir: PathBuf,
    /// The git dir shared by all worktrees of the repo.
    pub common_dir: PathBuf,
}

/// One record from `git worktree list --porcelain -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    /// The checked-out commit. `None` for the bare repo's own entry.
    pub head: Option<String>,
    /// The checked-out branch without `refs/heads/`. `None` when detached
    /// or bare.
    pub branch: Option<String>,
    /// This entry is the bare repo itself, not a working directory.
    pub bare: bool,
    pub detached: bool,
    /// `Some` when locked, with the reason (empty when none was given).
    pub locked: Option<String>,
    /// `Some` when git considers the worktree prunable (its directory is
    /// gone), with git's reason.
    pub prunable: Option<String>,
}

impl WorktreeEntry {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            head: None,
            branch: None,
            bare: false,
            detached: false,
            locked: None,
            prunable: None,
        }
    }
}

/// The parsed result of `git status --porcelain=v2 --branch -z`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusReport {
    /// The `HEAD` commit. `None` on a branch with no commits yet.
    pub oid: Option<String>,
    /// The checked-out branch. `None` when `HEAD` is detached.
    pub branch: Option<String>,
    /// The configured upstream, such as `origin/main`.
    pub upstream: Option<String>,
    /// Commits ahead of and behind the upstream. `None` when there is no
    /// upstream, or the upstream is configured but its ref is gone.
    pub ahead_behind: Option<(u32, u32)>,
    /// Tracked paths with staged or unstaged changes.
    pub changed: usize,
    /// Paths with unresolved merge conflicts.
    pub unmerged: usize,
    /// Untracked paths. A directory with nothing tracked in it shows once,
    /// with a trailing `/`.
    pub untracked: Vec<String>,
}

/// A repo's default branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultBranch {
    pub name: String,
    /// `origin/<name>` exists, so commits can be counted against it.
    pub on_origin: bool,
}

/// One commit, as listed under a worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
}

/// Something went wrong running git.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// The `git` process could not be started.
    #[error("could not run git (is it installed and on PATH?)")]
    Spawn(#[source] io::Error),

    /// git ran and exited with a failure.
    #[error("`git {args}` failed in {} ({status}): {stderr}", dir.display())]
    Failed {
        dir: PathBuf,
        args: String,
        status: ExitStatus,
        stderr: String,
    },

    /// git printed bytes that aren't valid UTF-8.
    #[error("`git {args}` in {} printed output that is not UTF-8", dir.display())]
    NotUtf8 { dir: PathBuf, args: String },

    /// git printed something drift doesn't understand.
    #[error("`git {args}` in {} printed unexpected output ({reason}): {output:?}", dir.display())]
    UnexpectedOutput {
        dir: PathBuf,
        args: String,
        reason: String,
        output: String,
    },
}

/// Runs the `git` command-line tool as a child process.
#[derive(Debug, Clone)]
pub struct GitCli {
    ssh_command: OsString,
    extra_env: Vec<(OsString, OsString)>,
}

impl Default for GitCli {
    fn default() -> Self {
        Self::new()
    }
}

impl GitCli {
    /// A runner that uses the user's git config and `GIT_SSH_COMMAND`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ssh_command: ssh_command_from(std::env::var_os("GIT_SSH_COMMAND")),
            extra_env: Vec::new(),
        }
    }

    /// Adds an environment variable to every git call. Tests use this to
    /// point git at an isolated config.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(dir).args(args);
        for var in REPO_ENV_VARS {
            cmd.env_remove(var);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            // An empty askpass makes git skip GUI password prompts too.
            .env("GIT_ASKPASS", "")
            .env("GIT_SSH_COMMAND", &self.ssh_command)
            // Stops `git status` from refreshing and rewriting the index.
            .env("GIT_OPTIONAL_LOCKS", "0")
            // English messages, so drift can recognize the ones it handles.
            .env("LC_ALL", "C")
            .envs(self.extra_env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null());
        cmd
    }

    /// Runs `git -C <dir> <args>` and returns the raw result, whatever the
    /// exit code. Every git call goes through here.
    fn output(&self, dir: &Path, args: &[&str]) -> Result<Output, GitError> {
        self.command(dir, args).output().map_err(GitError::Spawn)
    }

    /// Runs git and returns stdout, treating any non-zero exit as an error.
    fn run(&self, dir: &Path, args: &[&str]) -> Result<String, GitError> {
        let output = self.output(dir, args)?;
        if !output.status.success() {
            return Err(failed(dir, args, &output));
        }
        stdout(dir, args, output)
    }

    /// The branch `HEAD` points to, or `None` when `HEAD` is detached.
    fn head_branch(&self, repo: &Path) -> Result<Option<String>, GitError> {
        let args = ["symbolic-ref", "--quiet", "HEAD"];
        let output = self.output(repo, &args)?;
        match output.status.code() {
            Some(0) => {
                let text = stdout(repo, &args, output)?;
                parse_symbolic_ref(&text)
                    .map(Some)
                    .map_err(|reason| unexpected(repo, &args, reason, text))
            }
            // `--quiet` exits 1 with no message when HEAD is not a symref.
            Some(1) => Ok(None),
            _ => Err(failed(repo, &args, &output)),
        }
    }
}

impl Git for GitCli {
    fn probe(&self, dir: &Path) -> Result<Option<RepoProbe>, GitError> {
        let args = [
            "rev-parse",
            "--is-bare-repository",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ];
        let output = self.output(dir, &args)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if output.status.code() == Some(128) && stderr.contains("not a git repository") {
                return Ok(None);
            }
            return Err(failed(dir, &args, &output));
        }
        let text = stdout(dir, &args, output)?;
        parse_probe(&text)
            .map(Some)
            .map_err(|reason| unexpected(dir, &args, reason, text))
    }

    fn worktrees(&self, repo: &Path) -> Result<Vec<WorktreeEntry>, GitError> {
        let args = ["worktree", "list", "--porcelain", "-z"];
        let text = self.run(repo, &args)?;
        parse_worktrees(&text).map_err(|reason| unexpected(repo, &args, reason, text))
    }

    fn default_branch(&self, repo: &Path, bare: bool) -> Result<Option<DefaultBranch>, GitError> {
        let args = [
            "for-each-ref",
            "--format=%(refname)%00%(symref)",
            "refs/remotes/origin/",
        ];
        let text = self.run(repo, &args)?;
        let origin =
            parse_origin_refs(&text).map_err(|reason| unexpected(repo, &args, reason, text))?;

        let bare_head = if bare && origin.head.is_none() {
            self.head_branch(repo)?
        } else {
            None
        };

        Ok(pick_default_branch(
            origin.head.as_deref(),
            bare_head.as_deref(),
            &origin.branches,
        ))
    }

    fn status(&self, worktree: &Path) -> Result<StatusReport, GitError> {
        let args = [
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            // Overrides a status.showUntrackedFiles=no in the user's config.
            "--untracked-files=normal",
        ];
        let text = self.run(worktree, &args)?;
        parse_status(&text).map_err(|reason| unexpected(worktree, &args, reason, text))
    }

    fn operation_in_progress(&self, worktree: &Path) -> Result<bool, GitError> {
        let markers = ["MERGE_HEAD", "rebase-merge", "rebase-apply"];
        let args = [
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            markers[0],
            "--git-path",
            markers[1],
            "--git-path",
            markers[2],
        ];
        let text = self.run(worktree, &args)?;
        let paths = parse_paths(&text, markers.len())
            .map_err(|reason| unexpected(worktree, &args, reason, text))?;
        Ok(paths.iter().any(|p| p.exists()))
    }

    fn last_commit_time(&self, worktree: &Path) -> Result<i64, GitError> {
        let args = ["log", "-1", "--format=%ct", "HEAD"];
        let text = self.run(worktree, &args)?;
        parse_number(&text).map_err(|reason| unexpected(worktree, &args, reason, text))
    }

    fn commits_since(&self, worktree: &Path, base: &str) -> Result<Vec<Commit>, GitError> {
        let range = format!("{base}..HEAD");
        let args = ["log", "-z", "--format=%H %s", &range, "--"];
        let text = self.run(worktree, &args)?;
        parse_commits(&text).map_err(|reason| unexpected(worktree, &args, reason, text))
    }

    fn fetch(&self, repo: &Path) -> Result<(), GitError> {
        let args = [
            "fetch",
            "--quiet",
            "--prune",
            // Overrides fetch.pruneTags, which would delete local-only tags.
            "--no-prune-tags",
            "--no-write-fetch-head",
            "--no-auto-maintenance",
        ];
        self.run(repo, &args).map(drop)
    }

    fn stash_count(&self, repo: &Path) -> Result<usize, GitError> {
        let exists = ["reflog", "exists", "refs/stash"];
        let output = self.output(repo, &exists)?;
        match output.status.code() {
            Some(0) => {}
            Some(1) => return Ok(0),
            _ => return Err(failed(repo, &exists, &output)),
        }

        let args = ["rev-list", "--walk-reflogs", "--count", "refs/stash", "--"];
        let text = self.run(repo, &args)?;
        parse_number(&text).map_err(|reason| unexpected(repo, &args, reason, text))
    }
}

fn failed(dir: &Path, args: &[&str], output: &Output) -> GitError {
    GitError::Failed {
        dir: dir.to_path_buf(),
        args: args.join(" "),
        status: output.status,
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    }
}

fn stdout(dir: &Path, args: &[&str], output: Output) -> Result<String, GitError> {
    String::from_utf8(output.stdout).map_err(|_| GitError::NotUtf8 {
        dir: dir.to_path_buf(),
        args: args.join(" "),
    })
}

fn unexpected(dir: &Path, args: &[&str], reason: String, output: String) -> GitError {
    GitError::UnexpectedOutput {
        dir: dir.to_path_buf(),
        args: args.join(" "),
        reason,
        output,
    }
}

/// The ssh command git should use: the user's own, with `BatchMode=yes`
/// added so ssh fails instead of asking for a passphrase or host key, and a
/// connect timeout so a network that drops packets can't hang a fetch.
fn ssh_command_from(existing: Option<OsString>) -> OsString {
    let mut cmd = existing
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| OsString::from("ssh"));
    cmd.push(" -o BatchMode=yes -o ConnectTimeout=10");
    cmd
}

/// Parses the `true` / `false` that `git rev-parse --is-*` prints.
fn parse_bool(text: &str) -> Option<bool> {
    match text {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Parses `rev-parse --is-bare-repository --git-dir --git-common-dir`:
/// three lines.
fn parse_probe(text: &str) -> Result<RepoProbe, String> {
    let lines: Vec<&str> = text.lines().collect();
    let [bare, git_dir, common_dir] = lines.as_slice() else {
        return Err(format!("expected 3 lines, got {}", lines.len()));
    };
    let bare = parse_bool(bare).ok_or("first line is not true or false")?;
    let absolute = |line: &str| {
        let path = PathBuf::from(line);
        if path.is_absolute() {
            Ok(path)
        } else {
            Err(format!("{line:?} is not an absolute path"))
        }
    };
    Ok(RepoProbe {
        bare,
        git_dir: absolute(git_dir)?,
        common_dir: absolute(common_dir)?,
    })
}

/// Parses `git worktree list --porcelain -z`: records of NUL-terminated
/// `key[ value]` fields, each record ended by an extra NUL.
fn parse_worktrees(text: &str) -> Result<Vec<WorktreeEntry>, String> {
    let mut entries = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    let Some(body) = text.strip_suffix('\0') else {
        return if text.is_empty() {
            Ok(entries)
        } else {
            Err("output does not end with NUL".into())
        };
    };

    for field in body.split('\0') {
        if field.is_empty() {
            let entry = current.take().ok_or("empty record")?;
            entries.push(entry);
            continue;
        }
        let (key, value) = match field.split_once(' ') {
            Some((key, value)) => (key, Some(value)),
            None => (field, None),
        };
        if key == "worktree" {
            if current.is_some() {
                return Err("record has two worktree fields".into());
            }
            let path = value.ok_or("worktree field has no path")?;
            current = Some(WorktreeEntry::new(PathBuf::from(path)));
            continue;
        }
        let entry = current
            .as_mut()
            .ok_or_else(|| format!("field {key:?} comes before any worktree field"))?;
        match (key, value) {
            ("HEAD", Some(sha)) => entry.head = Some(sha.to_owned()),
            ("branch", Some(reference)) => {
                let branch = reference
                    .strip_prefix("refs/heads/")
                    .ok_or_else(|| format!("branch {reference:?} is not under refs/heads/"))?;
                entry.branch = Some(branch.to_owned());
            }
            ("bare", None) => entry.bare = true,
            ("detached", None) => entry.detached = true,
            ("locked", reason) => entry.locked = Some(reason.unwrap_or_default().to_owned()),
            ("prunable", reason) => entry.prunable = Some(reason.unwrap_or_default().to_owned()),
            _ => return Err(format!("unknown field {field:?}")),
        }
    }

    if current.is_some() {
        return Err("last record is not terminated".into());
    }
    Ok(entries)
}

/// What `origin` says about its branches.
#[derive(Debug, Default, PartialEq, Eq)]
struct OriginRefs {
    /// The branch `origin/HEAD` points to.
    head: Option<String>,
    /// Every branch on `origin`, in `for-each-ref` order.
    branches: Vec<String>,
}

/// Parses `for-each-ref --format=%(refname)%00%(symref) refs/remotes/origin/`.
fn parse_origin_refs(text: &str) -> Result<OriginRefs, String> {
    const PREFIX: &str = "refs/remotes/origin/";
    let mut refs = OriginRefs::default();
    for line in text.lines() {
        let (name, symref) = line
            .split_once('\0')
            .ok_or_else(|| format!("line {line:?} has no NUL separator"))?;
        let branch = name
            .strip_prefix(PREFIX)
            .filter(|b| !b.is_empty())
            .ok_or_else(|| format!("unexpected ref {name:?}"))?;
        if branch == "HEAD" {
            let target = symref
                .strip_prefix(PREFIX)
                .filter(|b| !b.is_empty())
                .ok_or_else(|| format!("origin/HEAD points to {symref:?}"))?;
            refs.head = Some(target.to_owned());
        } else {
            refs.branches.push(branch.to_owned());
        }
    }
    Ok(refs)
}

/// Parses `git symbolic-ref HEAD`: `refs/heads/<branch>`.
fn parse_symbolic_ref(text: &str) -> Result<String, String> {
    text.trim_end_matches('\n')
        .strip_prefix("refs/heads/")
        .filter(|b| !b.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "HEAD does not point into refs/heads/".to_owned())
}

/// Parses `git status --porcelain=v2 --branch -z`.
///
/// Every field ends with NUL. Header fields start with `# `; entry fields
/// start with their type (`1`, `2`, `u`, `?`). A rename entry (`2`) is
/// followed by one more field holding the original path.
fn parse_status(text: &str) -> Result<StatusReport, String> {
    let body = text
        .strip_suffix('\0')
        .ok_or("output does not end with NUL")?;
    let mut report = StatusReport::default();
    let mut saw_oid = false;
    let mut saw_head = false;
    let mut fields = body.split('\0');

    while let Some(field) = fields.next() {
        if let Some(header) = field.strip_prefix("# ") {
            let (key, value) = header
                .split_once(' ')
                .ok_or_else(|| format!("header {header:?} has no value"))?;
            match key {
                "branch.oid" => {
                    saw_oid = true;
                    report.oid = (value != "(initial)").then(|| value.to_owned());
                }
                "branch.head" => {
                    saw_head = true;
                    report.branch = (value != "(detached)").then(|| value.to_owned());
                }
                "branch.upstream" => report.upstream = Some(value.to_owned()),
                "branch.ab" => report.ahead_behind = Some(parse_ahead_behind(value)?),
                _ => return Err(format!("unknown header {key:?}")),
            }
            continue;
        }

        let (kind, rest) = field
            .split_once(' ')
            .ok_or_else(|| format!("entry {field:?} has no fields"))?;
        match kind {
            "1" => {
                entry_path(rest, 7)?;
                report.changed += 1;
            }
            "2" => {
                entry_path(rest, 8)?;
                fields
                    .next()
                    .filter(|orig| !orig.is_empty())
                    .ok_or("rename entry has no original path")?;
                report.changed += 1;
            }
            "u" => {
                entry_path(rest, 9)?;
                report.unmerged += 1;
            }
            "?" => report.untracked.push(rest.to_owned()),
            _ => return Err(format!("unknown entry type {kind:?}")),
        }
    }

    if !saw_oid || !saw_head {
        return Err("missing branch.oid or branch.head header".into());
    }
    Ok(report)
}

/// The path at the end of a status entry, after `fields` space-separated
/// fields. The path itself may contain spaces.
fn entry_path(rest: &str, fields: usize) -> Result<&str, String> {
    rest.splitn(fields + 1, ' ')
        .nth(fields)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| format!("entry {rest:?} has fewer fields than expected"))
}

/// Parses the value of `# branch.ab`: `+<ahead> -<behind>`.
fn parse_ahead_behind(value: &str) -> Result<(u32, u32), String> {
    let bad = || format!("branch.ab {value:?} is not +<ahead> -<behind>");
    let (ahead, behind) = value.split_once(' ').ok_or_else(bad)?;
    let ahead = ahead.strip_prefix('+').ok_or_else(bad)?;
    let behind = behind.strip_prefix('-').ok_or_else(bad)?;
    Ok((
        ahead.parse().map_err(|_| bad())?,
        behind.parse().map_err(|_| bad())?,
    ))
}

/// Parses `git log -z --format=%H %s`: NUL-separated `<hash> <subject>`.
fn parse_commits(text: &str) -> Result<Vec<Commit>, String> {
    text.split('\0')
        .filter(|record| !record.is_empty())
        .map(|record| {
            let (hash, subject) = record
                .split_once(' ')
                .ok_or_else(|| format!("commit {record:?} has no subject separator"))?;
            let is_hash =
                matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit());
            if !is_hash {
                return Err(format!("{hash:?} is not a commit hash"));
            }
            Ok(Commit {
                hash: hash.to_owned(),
                subject: subject.to_owned(),
            })
        })
        .collect()
}

/// Parses a single number on one line, as `--count` and `%ct` print.
fn parse_number<T: std::str::FromStr>(text: &str) -> Result<T, String> {
    let lines: Vec<&str> = text.lines().collect();
    let [line] = lines.as_slice() else {
        return Err(format!("expected 1 line, got {}", lines.len()));
    };
    line.parse()
        .map_err(|_| format!("{line:?} is not a valid number"))
}

/// Parses one absolute path per line, as `rev-parse --git-path` prints.
fn parse_paths(text: &str, expected: usize) -> Result<Vec<PathBuf>, String> {
    let paths: Vec<PathBuf> = text.lines().map(PathBuf::from).collect();
    if paths.len() != expected {
        return Err(format!("expected {expected} lines, got {}", paths.len()));
    }
    if let Some(relative) = paths.iter().find(|p| !p.is_absolute()) {
        return Err(format!("{} is not an absolute path", relative.display()));
    }
    Ok(paths)
}

/// The default branch, from the checks in the order `SPEC.md` gives.
/// `origin_head` and `origin_branches` must only name refs that exist,
/// which `for-each-ref` guarantees (it skips a dangling `origin/HEAD`).
fn pick_default_branch(
    origin_head: Option<&str>,
    bare_head: Option<&str>,
    origin_branches: &[String],
) -> Option<DefaultBranch> {
    let on_origin = |name: &str| origin_branches.iter().any(|b| b == name);
    let (name, on_origin) = if let Some(head) = origin_head {
        (head, true)
    } else if let Some(head) = bare_head {
        (head, on_origin(head))
    } else {
        let name = ["main", "master"].into_iter().find(|n| on_origin(n))?;
        (name, true)
    };
    Some(DefaultBranch {
        name: name.to_owned(),
        on_origin,
    })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn parse_bool_reads_true_and_false() {
        assert_eq!(parse_bool("true"), Some(true));
        assert_eq!(parse_bool("false"), Some(false));
    }

    #[test]
    fn parse_bool_rejects_anything_else() {
        assert_eq!(parse_bool(""), None);
        assert_eq!(parse_bool("yes"), None);
        assert_eq!(parse_bool("True"), None);
        assert_eq!(parse_bool("true\n"), None);
    }

    #[test]
    fn parse_probe_reads_three_lines() {
        assert_eq!(
            parse_probe("true\n/code/o/r/.git\n/code/o/r/.git\n"),
            Ok(RepoProbe {
                bare: true,
                git_dir: "/code/o/r/.git".into(),
                common_dir: "/code/o/r/.git".into(),
            })
        );
        assert_eq!(
            parse_probe("false\n/code/o/r/.git/worktrees/x\n/code/o/r/.git\n"),
            Ok(RepoProbe {
                bare: false,
                git_dir: "/code/o/r/.git/worktrees/x".into(),
                common_dir: "/code/o/r/.git".into(),
            })
        );
    }

    #[test]
    fn parse_probe_keeps_spaces_in_paths() {
        let probe = parse_probe("false\n/my code/r/.git\n/my code/r/.git\n").unwrap();
        assert_eq!(probe.git_dir, PathBuf::from("/my code/r/.git"));
    }

    #[test]
    fn parse_probe_rejects_wrong_shapes() {
        assert!(parse_probe("").is_err());
        assert!(parse_probe("true\n/a\n").is_err());
        assert!(parse_probe("maybe\n/a\n/a\n").is_err());
        assert!(parse_probe("true\n/a\n/a\n/a\n").is_err());
        assert!(parse_probe("true\nrelative\n/a\n").is_err());
    }

    #[test]
    fn parse_worktrees_reads_a_bare_repo_with_worktrees() {
        let text = "worktree /c/o/r/.git\0bare\0\0\
                    worktree /c/o/r/main\0HEAD abc123\0branch refs/heads/main\0\0\
                    worktree /c/o/r/zed\0HEAD def456\0branch refs/heads/zed\0\0";
        let mut main = WorktreeEntry::new("/c/o/r/main".into());
        main.head = Some("abc123".into());
        main.branch = Some("main".into());
        let mut zed = WorktreeEntry::new("/c/o/r/zed".into());
        zed.head = Some("def456".into());
        zed.branch = Some("zed".into());
        let mut bare = WorktreeEntry::new("/c/o/r/.git".into());
        bare.bare = true;

        assert_eq!(parse_worktrees(text), Ok(vec![bare, main, zed]));
    }

    #[test]
    fn parse_worktrees_reads_detached_locked_and_prunable() {
        let text = "worktree /c/o/r\0HEAD abc\0detached\0\0\
                    worktree /c/o/r-locked\0HEAD abc\0branch refs/heads/a\0locked\0\0\
                    worktree /c/o/r-why\0HEAD abc\0branch refs/heads/b\0locked on a usb\ndrive\0\0\
                    worktree /c/o/gone dir\0HEAD abc\0branch refs/heads/c\0prunable gitdir file points to non-existent location\0\0";
        let entries = parse_worktrees(text).unwrap();

        assert_eq!(entries.len(), 4);
        assert!(entries[0].detached);
        assert_eq!(entries[0].branch, None);
        assert_eq!(entries[1].locked.as_deref(), Some(""));
        assert_eq!(entries[2].locked.as_deref(), Some("on a usb\ndrive"));
        assert_eq!(entries[3].path, PathBuf::from("/c/o/gone dir"));
        assert_eq!(
            entries[3].prunable.as_deref(),
            Some("gitdir file points to non-existent location")
        );
    }

    #[test]
    fn parse_worktrees_reads_unicode_paths() {
        let text = "worktree /c/o/ré pö\0HEAD abc\0branch refs/heads/main\0\0";
        let entries = parse_worktrees(text).unwrap();
        assert_eq!(entries[0].path, PathBuf::from("/c/o/ré pö"));
    }

    #[test]
    fn parse_worktrees_rejects_unknown_or_malformed_output() {
        // Unknown field.
        assert!(parse_worktrees("worktree /a\0HEAD abc\0sparkly\0\0").is_err());
        // Field before any `worktree` line.
        assert!(parse_worktrees("HEAD abc\0\0").is_err());
        // Record not terminated.
        assert!(parse_worktrees("worktree /a\0HEAD abc\0").is_err());
        // Branch outside refs/heads/.
        assert!(parse_worktrees("worktree /a\0HEAD abc\0branch main\0\0").is_err());
        // Missing values.
        assert!(parse_worktrees("worktree\0\0").is_err());
        assert!(parse_worktrees("worktree /a\0HEAD\0\0").is_err());
        // Value on a flag.
        assert!(parse_worktrees("worktree /a\0bare yes\0\0").is_err());
        // Newline-separated output (forgot -z).
        assert!(parse_worktrees("worktree /a\nHEAD abc\n\n").is_err());
    }

    #[test]
    fn parse_origin_refs_reads_head_and_branches() {
        let text = "refs/remotes/origin/HEAD\0refs/remotes/origin/trunk\n\
                    refs/remotes/origin/feature/x\0\n\
                    refs/remotes/origin/main\0\n\
                    refs/remotes/origin/trunk\0\n";
        assert_eq!(
            parse_origin_refs(text),
            Ok(OriginRefs {
                head: Some("trunk".into()),
                branches: vec!["feature/x".into(), "main".into(), "trunk".into()],
            })
        );
        assert_eq!(parse_origin_refs(""), Ok(OriginRefs::default()));
        assert_eq!(
            parse_origin_refs("refs/remotes/origin/master\0\n"),
            Ok(OriginRefs {
                head: None,
                branches: vec!["master".into()],
            })
        );
    }

    #[test]
    fn parse_origin_refs_rejects_unexpected_refs() {
        assert!(parse_origin_refs("refs/remotes/origin/HEAD\0refs/heads/main\n").is_err());
        assert!(parse_origin_refs("refs/remotes/origin/HEAD\0\n").is_err());
        assert!(parse_origin_refs("refs/remotes/upstream/main\0\n").is_err());
        assert!(parse_origin_refs("refs/remotes/origin/\0\n").is_err());
        assert!(parse_origin_refs("refs/remotes/origin/main\n").is_err());
    }

    #[test]
    fn parse_symbolic_ref_strips_refs_heads() {
        assert_eq!(parse_symbolic_ref("refs/heads/main\n"), Ok("main".into()));
        assert_eq!(
            parse_symbolic_ref("refs/heads/feature/x\n"),
            Ok("feature/x".into())
        );
        assert!(parse_symbolic_ref("refs/remotes/origin/main\n").is_err());
        assert!(parse_symbolic_ref("").is_err());
    }

    fn branch(name: &str, on_origin: bool) -> DefaultBranch {
        DefaultBranch {
            name: name.into(),
            on_origin,
        }
    }

    #[test]
    fn default_branch_prefers_origin_head_which_is_on_origin() {
        let both = ["main".to_owned(), "master".to_owned()];
        assert_eq!(
            pick_default_branch(Some("trunk"), Some("dev"), &both),
            Some(branch("trunk", true))
        );
    }

    #[test]
    fn default_branch_falls_back_to_bare_head_then_main_then_master() {
        let both = ["main".to_owned(), "master".to_owned()];
        let master = ["master".to_owned()];
        assert_eq!(
            pick_default_branch(None, Some("dev"), &both),
            Some(branch("dev", false))
        );
        assert_eq!(
            pick_default_branch(None, None, &both),
            Some(branch("main", true))
        );
        assert_eq!(
            pick_default_branch(None, None, &master),
            Some(branch("master", true))
        );
        assert_eq!(pick_default_branch(None, None, &[]), None);
    }

    #[test]
    fn default_branch_from_bare_head_is_on_origin_when_listed() {
        let branches = ["feature".to_owned(), "trunk".to_owned()];
        assert_eq!(
            pick_default_branch(None, Some("trunk"), &branches),
            Some(branch("trunk", true))
        );
    }

    #[test]
    fn default_branch_main_wins_over_master_whatever_the_listing_order() {
        let branches = ["a".to_owned(), "main".to_owned(), "master".to_owned()];
        assert_eq!(
            pick_default_branch(None, None, &branches),
            Some(branch("main", true))
        );
        let branches = ["a".to_owned(), "master".to_owned()];
        assert_eq!(
            pick_default_branch(None, None, &branches),
            Some(branch("master", true))
        );
        let branches = ["a".to_owned()];
        assert_eq!(pick_default_branch(None, None, &branches), None);
    }

    const OID: &str = "aebc8d06a6ca9bee4fa3b31430c42d5c59c4fe64";

    fn status_text(fields: &[&str]) -> String {
        fields.iter().fold(String::new(), |mut text, field| {
            text.push_str(field);
            text.push('\0');
            text
        })
    }

    #[test]
    fn parse_status_reads_a_clean_tracking_branch() {
        let text = status_text(&[
            &format!("# branch.oid {OID}"),
            "# branch.head main",
            "# branch.upstream origin/main",
            "# branch.ab +2 -3",
        ]);
        assert_eq!(
            parse_status(&text),
            Ok(StatusReport {
                oid: Some(OID.into()),
                branch: Some("main".into()),
                upstream: Some("origin/main".into()),
                ahead_behind: Some((2, 3)),
                changed: 0,
                unmerged: 0,
                untracked: vec![],
            })
        );
    }

    #[test]
    fn parse_status_reads_initial_detached_and_gone_upstream() {
        let initial = parse_status(&status_text(&[
            "# branch.oid (initial)",
            "# branch.head main",
        ]))
        .unwrap();
        assert_eq!(initial.oid, None);
        assert_eq!(initial.branch.as_deref(), Some("main"));
        assert_eq!(initial.upstream, None);

        let detached = parse_status(&status_text(&[
            &format!("# branch.oid {OID}"),
            "# branch.head (detached)",
        ]))
        .unwrap();
        assert_eq!(detached.branch, None);

        // Upstream configured but its ref is gone: no branch.ab line.
        let gone = parse_status(&status_text(&[
            &format!("# branch.oid {OID}"),
            "# branch.head feat",
            "# branch.upstream origin/feat",
        ]))
        .unwrap();
        assert_eq!(gone.upstream.as_deref(), Some("origin/feat"));
        assert_eq!(gone.ahead_behind, None);
    }

    #[test]
    fn parse_status_counts_changes_and_lists_untracked() {
        let h = "78981922613b2afb6025042ff6bd878ac1994e85";
        let text = status_text(&[
            &format!("# branch.oid {OID}"),
            "# branch.head main",
            &format!("1 .M N... 100644 100644 100644 {h} {h} a file"),
            &format!("2 R. N... 100644 100644 100644 {h} {h} R100 new name"),
            "old name",
            &format!("u UU N... 100644 100644 100644 100644 {h} {h} {h} conflicted"),
            "? d/",
            "? new file",
            "? ré sumé.md",
        ]);
        let report = parse_status(&text).unwrap();
        assert_eq!(report.changed, 2);
        assert_eq!(report.unmerged, 1);
        assert_eq!(report.untracked, ["d/", "new file", "ré sumé.md"]);
    }

    #[test]
    fn parse_status_rejects_unknown_or_malformed_output() {
        let head = format!("# branch.oid {OID}\0# branch.head main\0");
        let bad = [
            // Unknown header and entry types.
            format!("{head}# stash 2\0"),
            format!("{head}! ignored\0"),
            format!("{head}x what\0"),
            // Rename without its original path.
            format!("{head}2 R. N... 100644 100644 100644 a b R100 new\0"),
            // Ordinary entry with too few fields.
            format!("{head}1 .M N... a\0"),
            // Bad ahead/behind.
            format!("{head}# branch.upstream origin/main\0# branch.ab 2 3\0"),
            format!("{head}# branch.upstream origin/main\0# branch.ab +x -3\0"),
            // Missing branch headers.
            "? a\0".to_owned(),
            // Not NUL-terminated.
            format!("# branch.oid {OID}\n# branch.head main\n"),
        ];
        for text in bad {
            assert!(parse_status(&text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn parse_commits_reads_hash_and_subject() {
        let text = format!("{OID} fix the thing\0{OID} \0{OID} add ré sumé\0");
        assert_eq!(
            parse_commits(&text),
            Ok(vec![
                Commit {
                    hash: OID.into(),
                    subject: "fix the thing".into()
                },
                Commit {
                    hash: OID.into(),
                    subject: String::new()
                },
                Commit {
                    hash: OID.into(),
                    subject: "add ré sumé".into()
                },
            ])
        );
        assert_eq!(parse_commits(""), Ok(vec![]));
        assert!(parse_commits("nohash\0").is_err());
        assert!(parse_commits("short subject\0").is_err());
    }

    #[test]
    fn parse_number_reads_one_line() {
        assert_eq!(parse_number::<i64>("1732550400\n"), Ok(1_732_550_400));
        assert_eq!(parse_number::<usize>("2\n"), Ok(2));
        assert!(parse_number::<usize>("").is_err());
        assert!(parse_number::<usize>("2\n3\n").is_err());
        assert!(parse_number::<usize>("-1\n").is_err());
    }

    #[test]
    fn parse_paths_reads_absolute_lines() {
        assert_eq!(
            parse_paths("/a/MERGE_HEAD\n/a/rebase merge\n", 2),
            Ok(vec!["/a/MERGE_HEAD".into(), "/a/rebase merge".into()])
        );
        assert!(parse_paths("/a\n", 2).is_err());
        assert!(parse_paths("/a\nrelative\n", 2).is_err());
    }

    #[test]
    fn ssh_command_defaults_to_ssh_in_batch_mode() {
        let expected = "ssh -o BatchMode=yes -o ConnectTimeout=10";
        assert_eq!(ssh_command_from(None), expected);
        assert_eq!(ssh_command_from(Some(OsString::new())), expected);
    }

    #[test]
    fn ssh_command_keeps_the_users_command() {
        assert_eq!(
            ssh_command_from(Some("ssh -i ~/.ssh/work".into())),
            "ssh -i ~/.ssh/work -o BatchMode=yes -o ConnectTimeout=10"
        );
    }

    #[test]
    fn command_sets_a_no_prompt_read_only_environment() {
        let cmd = GitCli::new().command(Path::new("/repo"), &["status"]);
        let envs: Vec<(&OsStr, Option<&OsStr>)> = cmd.get_envs().collect();
        let value = |key: &str| {
            envs.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        };

        assert_eq!(value("GIT_TERMINAL_PROMPT"), Some(Some("0".into())));
        assert_eq!(value("GIT_ASKPASS"), Some(Some(String::new())));
        assert_eq!(value("GIT_OPTIONAL_LOCKS"), Some(Some("0".into())));
        assert_eq!(value("LC_ALL"), Some(Some("C".into())));
        let ssh = value("GIT_SSH_COMMAND").flatten().unwrap_or_default();
        assert!(ssh.contains(" -o BatchMode=yes"), "GIT_SSH_COMMAND: {ssh}");
        for var in REPO_ENV_VARS {
            assert_eq!(value(var), Some(None), "{var} should be removed");
        }

        let args: Vec<&OsStr> = cmd.get_args().collect();
        assert_eq!(args, ["-C", "/repo", "status"]);
    }
}

//! The only place drift runs `git`.
//!
//! Every git call goes through [`GitCli::run`], which sets up an environment
//! where git can never prompt and never writes to a repo as a side effect.
//! Callers use the typed methods on the [`Git`] trait, so a library could
//! replace a hot path later without touching them.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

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

/// Typed access to the git operations drift needs.
pub trait Git {
    /// Whether `dir` is a bare repository.
    ///
    /// # Errors
    ///
    /// Fails when `dir` is not inside a git repository, when git can't be
    /// run, or when git prints something other than `true` or `false`.
    fn is_bare_repository(&self, dir: &Path) -> Result<bool, GitError>;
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
    #[error("`git {args}` in {} printed unexpected output: {output:?}", dir.display())]
    UnexpectedOutput {
        dir: PathBuf,
        args: String,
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
            .envs(self.extra_env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null());
        cmd
    }

    /// Runs `git -C <dir> <args>` and returns its stdout.
    fn run(&self, dir: &Path, args: &[&str]) -> Result<String, GitError> {
        let output = self.command(dir, args).output().map_err(GitError::Spawn)?;

        if !output.status.success() {
            return Err(GitError::Failed {
                dir: dir.to_path_buf(),
                args: args.join(" "),
                status: output.status,
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }

        String::from_utf8(output.stdout).map_err(|_| GitError::NotUtf8 {
            dir: dir.to_path_buf(),
            args: args.join(" "),
        })
    }
}

impl Git for GitCli {
    fn is_bare_repository(&self, dir: &Path) -> Result<bool, GitError> {
        let args = ["rev-parse", "--is-bare-repository"];
        let output = self.run(dir, &args)?;
        parse_bool(&output).ok_or_else(|| GitError::UnexpectedOutput {
            dir: dir.to_path_buf(),
            args: args.join(" "),
            output,
        })
    }
}

/// The ssh command git should use: the user's own, with `BatchMode=yes`
/// added so ssh fails instead of asking for a passphrase or host key.
fn ssh_command_from(existing: Option<OsString>) -> OsString {
    let mut cmd = existing
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| OsString::from("ssh"));
    cmd.push(" -o BatchMode=yes");
    cmd
}

/// Parses the `true` / `false` that `git rev-parse --is-*` prints.
fn parse_bool(output: &str) -> Option<bool> {
    match output.strip_suffix('\n').unwrap_or(output) {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn parse_bool_reads_true_and_false() {
        assert_eq!(parse_bool("true\n"), Some(true));
        assert_eq!(parse_bool("false\n"), Some(false));
        assert_eq!(parse_bool("true"), Some(true));
    }

    #[test]
    fn parse_bool_rejects_anything_else() {
        assert_eq!(parse_bool(""), None);
        assert_eq!(parse_bool("yes\n"), None);
        assert_eq!(parse_bool("True\n"), None);
        assert_eq!(parse_bool("true\nfalse\n"), None);
    }

    #[test]
    fn ssh_command_defaults_to_ssh_in_batch_mode() {
        assert_eq!(ssh_command_from(None), "ssh -o BatchMode=yes");
        assert_eq!(
            ssh_command_from(Some(OsString::new())),
            "ssh -o BatchMode=yes"
        );
    }

    #[test]
    fn ssh_command_keeps_the_users_command() {
        assert_eq!(
            ssh_command_from(Some("ssh -i ~/.ssh/work".into())),
            "ssh -i ~/.ssh/work -o BatchMode=yes"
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
        let ssh = value("GIT_SSH_COMMAND").flatten().unwrap_or_default();
        assert!(ssh.ends_with(" -o BatchMode=yes"), "GIT_SSH_COMMAND: {ssh}");
        for var in REPO_ENV_VARS {
            assert_eq!(value(var), Some(None), "{var} should be removed");
        }

        let args: Vec<&OsStr> = cmd.get_args().collect();
        assert_eq!(args, ["-C", "/repo", "status"]);
    }
}

//! Runs the built `drift` binary and checks its basic CLI behavior.

mod common;

use assert_cmd::Command;
use common::Fixture;

fn drift() -> Command {
    Command::cargo_bin("drift").unwrap()
}

#[test]
fn help_lists_repos_subcommand() {
    let output = drift()
        .arg("--help")
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("repos"), "help output: {stdout}");
}

#[test]
fn version_prints_package_version() {
    let output = drift()
        .arg("--version")
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        stdout.trim(),
        format!("drift {}", env!("CARGO_PKG_VERSION"))
    );
}

/// drift with `HOME` pointed at the fixture, so it scans the fixture's
/// `code` directory and git sees only the fixture's config.
fn drift_in(fx: &Fixture) -> Command {
    let mut cmd = drift();
    cmd.env("HOME", fx.home())
        .envs(fx.env())
        .env_remove("NO_COLOR")
        .env_remove("CLICOLOR_FORCE");
    cmd
}

fn stdout_of(cmd: &mut Command) -> String {
    let output = cmd.assert().success().get_output().clone();
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn repos_prints_the_tree_without_color_when_piped() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let repo = fx.bare(&remote, "tstapleton", "dotfiles");
    let zed = fx.add_worktree(&repo, "zed");
    std::fs::write(zed.join("notes.md"), "x").unwrap();

    let stdout = stdout_of(drift_in(&fx).arg("repos"));

    assert_eq!(
        stdout,
        "tstapleton\n\
         \x20 dotfiles\n\
         \x20   main *  clean                   just now\n\
         \x20   zed     untracked, no upstream  just now\n\
         \x20     ? notes.md\n"
    );
}

#[test]
fn bare_drift_runs_the_repos_check() {
    let fx = Fixture::new();
    fx.clone(&fx.remote("r"), "o", "r");

    let bare = stdout_of(&mut drift_in(&fx));
    let repos = stdout_of(drift_in(&fx).arg("repos"));

    assert_eq!(bare, repos);
    assert!(bare.starts_with("o\n  r\n    main *"), "{bare}");
}

#[test]
fn nothing_under_code_prints_nothing() {
    let fx = Fixture::new();
    assert_eq!(stdout_of(drift_in(&fx).arg("repos")), "");
}

#[test]
fn missing_code_directory_is_an_error_with_exit_code_2() {
    let fx = Fixture::new();
    std::fs::remove_dir(fx.root()).unwrap();

    let output = drift_in(&fx)
        .arg("repos")
        .assert()
        .code(2)
        .get_output()
        .clone();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert!(stderr.starts_with("drift: could not read "), "{stderr}");
    assert!(
        stderr.contains("caused by: No such file or directory"),
        "{stderr}"
    );
}

#[test]
fn unknown_subcommand_is_an_error() {
    drift().arg("nope").assert().failure().code(2);
}

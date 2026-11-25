//! Runs the built `drift` binary and checks its basic CLI behavior.

use assert_cmd::Command;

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

#[test]
fn repos_exits_zero() {
    drift().arg("repos").assert().success().stdout("");
}

#[test]
fn bare_drift_exits_zero() {
    drift().assert().success().stdout("");
}

#[test]
fn unknown_subcommand_is_an_error() {
    drift().arg("nope").assert().failure().code(2);
}

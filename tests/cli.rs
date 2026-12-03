//! Runs the built `drift` binary and checks its basic CLI behavior.

mod common;

use std::path::{Path, PathBuf};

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
        .env_remove("XDG_CONFIG_HOME")
        .envs(fx.env())
        .env_remove("NO_COLOR")
        .env_remove("CLICOLOR_FORCE");
    cmd
}

fn stdout_of(cmd: &mut Command) -> String {
    stdout_with_code(cmd, 0)
}

fn stdout_with_code(cmd: &mut Command, code: i32) -> String {
    let output = cmd.assert().code(code).get_output().clone();
    String::from_utf8(output.stdout).unwrap()
}

fn stderr_with_code(cmd: &mut Command, code: i32) -> String {
    let output = cmd.assert().code(code).get_output().clone();
    String::from_utf8(output.stderr).unwrap()
}

fn parse_json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn repos_prints_the_tree_without_color_when_piped() {
    let fx = Fixture::new();
    let remote = fx.remote("dotfiles");
    let repo = fx.bare(&remote, "tstapleton", "dotfiles");
    let zed = fx.add_worktree(&repo, "zed");
    std::fs::write(zed.join("notes.md"), "x").unwrap();

    let stdout = stdout_with_code(drift_in(&fx).arg("repos"), 1);

    assert_eq!(
        stdout,
        "tstapleton\n\
         \x20 dotfiles\n\
         \x20   main *  clean                   just now\n\
         \x20   zed     untracked, no upstream  just now\n\
         \x20     ? notes.md\n"
    );
}

/// Sets up the `dotfiles` and `software` checks in the fixture's home,
/// apart from the real machine: a dotfiles repo at `~/dots` with `~/.zshrc`
/// linked, a Brewfile with `bat` and cask `zed`, an app folder at `~/Apps`
/// with `Zed.app`, and a fake `brew` in `~/bin` that reports exactly those
/// plus `extra_leaves` as installed. Returns the config file to pass with
/// `--config`.
fn machine(fx: &Fixture, extra_leaves: &[&str]) -> PathBuf {
    let home = fx.home();
    let dots = home.join("dots");
    std::fs::create_dir_all(dots.join("home")).unwrap();
    std::fs::write(dots.join("home/.zshrc"), "x").unwrap();
    std::os::unix::fs::symlink(dots.join("home/.zshrc"), home.join(".zshrc")).unwrap();
    std::fs::write(dots.join("Brewfile"), "brew \"bat\"\ncask \"zed\"\n").unwrap();
    std::fs::create_dir_all(home.join("Apps/Zed.app/Contents")).unwrap();

    let leaves = std::iter::once("bat")
        .chain(extra_leaves.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    let brew = format!(
        r#"#!/bin/sh
case "$*" in
  "bundle list --formula --file "*) echo bat ;;
  "bundle list --cask --file "*) echo zed ;;
  "list --formula") printf '%s\n' bat libgit2 {leaves} ;;
  "list --cask") echo zed ;;
  "leaves --installed-on-request") printf '%s\n' {leaves} ;;
  "update") ;;
  "outdated --json=v2") echo '{{"formulae": [], "casks": []}}' ;;
  "info --cask --json=v2 zed") echo '{{"casks": [{{"artifacts": [{{"app": ["Zed.app"]}}]}}]}}' ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#
    );
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("brew"), brew).unwrap();
    std::fs::set_permissions(
        bin.join("brew"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();

    let config = home.join("drift.toml");
    std::fs::write(
        &config,
        "[dotfiles]\nrepo = \"~/dots\"\n[software]\nbrewfile = \"~/dots/Brewfile\"\napp_dirs = [\"~/Apps\"]\n",
    )
    .unwrap();
    config
}

/// drift with [`machine`]'s config and fake `brew` first on `PATH`.
fn drift_on(fx: &Fixture, config: &Path) -> Command {
    let path = std::env::join_paths(
        std::iter::once(fx.home().join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut cmd = drift_in(fx);
    cmd.arg("--config").arg(config).env("PATH", path);
    cmd
}

#[test]
fn bare_drift_runs_every_check_under_a_header() {
    let fx = Fixture::new();
    fx.clone(&fx.remote("r"), "o", "r");
    let config = machine(&fx, &[]);

    let bare = stdout_of(&mut drift_on(&fx, &config));
    let repos = stdout_of(drift_on(&fx, &config).arg("repos"));

    assert_eq!(
        bare,
        format!("[repos]\n{repos}\n[dotfiles]\nclean\n\n[software]\nclean\n")
    );
    assert!(repos.starts_with("o\n  r\n    main *"), "{repos}");
}

#[test]
fn dotfiles_lists_what_only_this_machine_has_and_exits_1() {
    let fx = Fixture::new();
    let config = machine(&fx, &[]);
    std::fs::write(fx.home().join(".npmrc"), "x").unwrap();
    std::fs::remove_file(fx.home().join(".zshrc")).unwrap();

    let stdout = stdout_with_code(drift_on(&fx, &config).arg("dotfiles"), 1);

    assert_eq!(
        stdout,
        "not tracked\n  ~/.npmrc\n  to add: drift dotfiles adopt ~/.npmrc\n\
         not applied\n  ~/.zshrc  missing link\n"
    );
}

#[test]
fn adopt_moves_files_into_the_repo_and_links_them_back_after_yes() {
    let fx = Fixture::new();
    let config = machine(&fx, &[]);
    let home = fx.home();
    std::fs::write(home.join(".npmrc"), "x").unwrap();
    std::fs::create_dir_all(home.join(".config/zed")).unwrap();
    std::fs::write(home.join(".config/zed/settings.json"), "x").unwrap();

    let output = drift_on(&fx, &config)
        .current_dir(&home)
        .args(["dotfiles", "adopt", ".npmrc", ".config/zed/settings.json"])
        .arg(".config/zed/")
        .arg(home.join(".nope"))
        .write_stdin("y\n")
        .assert()
        .code(1)
        .get_output()
        .clone();

    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "Move into ~/dots/home and link back:\n\
         \x20 ~/.config/zed/settings.json\n\
         \x20 ~/.npmrc\n\
         Adopt 2 file(s)? [y/N] Adopted 2 file(s).\n"
    );
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "skip: ~/.config/zed is a folder; adopt the files in it\n\
         skip: ~/.nope doesn't exist\n"
    );
    for path in [".npmrc", ".config/zed/settings.json"] {
        let in_repo = home.join("dots/home").join(path);
        assert_eq!(std::fs::read_link(home.join(path)).unwrap(), in_repo);
    }
    stdout_with_code(drift_on(&fx, &config).arg("dotfiles"), 0);
}

#[test]
fn adopt_changes_nothing_without_yes() {
    let fx = Fixture::new();
    let config = machine(&fx, &[]);
    let npmrc = fx.home().join(".npmrc");
    std::fs::write(&npmrc, "x").unwrap();

    let stdout = stdout_with_code(
        drift_on(&fx, &config)
            .args(["dotfiles", "adopt"])
            .arg(&npmrc)
            .write_stdin("n\n"),
        1,
    );

    assert!(stdout.ends_with("[y/N] Cancelled.\n"), "{stdout}");
    assert!(std::fs::symlink_metadata(&npmrc).unwrap().is_file());
}

#[test]
fn adopt_has_no_json_output() {
    let fx = Fixture::new();
    let config = machine(&fx, &[]);

    let stderr = stderr_with_code(
        drift_on(&fx, &config).args(["dotfiles", "adopt", "--json", "x"]),
        2,
    );

    assert_eq!(stderr, "drift: drift dotfiles adopt has no JSON output\n");
}

#[test]
fn dotfiles_not_applied_alone_exits_0() {
    let fx = Fixture::new();
    let config = machine(&fx, &[]);
    std::fs::remove_file(fx.home().join(".zshrc")).unwrap();

    let json = parse_json(&stdout_of(
        drift_on(&fx, &config).args(["dotfiles", "--json"]),
    ));

    assert_eq!(json["command"], "dotfiles");
    assert_eq!(json["data"]["local_only"], false);
    assert_eq!(json["data"]["not_applied"][0]["state"], "missing");
}

#[test]
fn software_lists_untracked_packages_and_exits_1() {
    let fx = Fixture::new();
    let config = machine(&fx, &["llm"]);

    let stdout = stdout_with_code(drift_on(&fx, &config).arg("software"), 1);

    assert_eq!(
        stdout,
        "not tracked\n  brew \"llm\"\n  to add: brew bundle add llm\n"
    );
}

#[test]
fn ignore_files_next_to_the_config_file_skip_dotfiles_and_apps() {
    let fx = Fixture::new();
    let config = machine(&fx, &[]);
    std::fs::write(fx.home().join(".npmrc"), "x").unwrap();
    std::fs::create_dir_all(fx.home().join("Apps/Festivitas.app/Contents")).unwrap();

    let before = stdout_with_code(&mut drift_on(&fx, &config), 1);
    assert!(before.contains("~/.npmrc"), "{before}");
    assert!(before.contains("Festivitas.app"), "{before}");

    let dir = config.parent().unwrap();
    std::fs::write(dir.join("home.ignore"), "# npm's settings\n.npmrc\n").unwrap();
    std::fs::write(
        dir.join("apps.ignore"),
        "# installed by hand\nFestivitas.app  # https://festivitas.app/\n",
    )
    .unwrap();

    drift_on(&fx, &config).assert().code(0);
}

#[test]
fn a_failed_check_still_prints_the_others_and_exits_2() {
    let fx = Fixture::new();
    let config = machine(&fx, &[]);
    std::fs::remove_file(fx.home().join("dots/Brewfile")).unwrap();

    let output = drift_on(&fx, &config).output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout, "[repos]\nno repos\n\n[dotfiles]\nclean\n");
    assert!(
        stderr.starts_with("drift: could not read ") && stderr.contains("Brewfile"),
        "{stderr}"
    );
}

#[test]
fn nothing_under_code_prints_no_repos() {
    let fx = Fixture::new();
    assert_eq!(stdout_of(drift_in(&fx).arg("repos")), "no repos\n");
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

#[test]
fn exit_code_is_0_when_everything_is_on_the_remote() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    let repo = fx.bare(&remote, "o", "r");
    // Behind and never-pushed-but-empty branches aren't local-only work.
    fx.add_worktree(&repo, "fresh");
    let other = fx.other_machine(&remote, "laptop");
    fx.commit(&other, "x", "x", "theirs");
    fx.git(&other, &["push", "--quiet"]);

    let stdout = stdout_of(drift_in(&fx).arg("repos"));

    assert!(stdout.contains("behind 1"), "{stdout}");
    assert!(stdout.contains("no upstream"), "{stdout}");
}

#[test]
fn exit_code_is_1_for_each_kind_of_local_only_work() {
    type Setup = fn(&Fixture, &Path);
    let cases: [(&str, Setup); 4] = [
        ("uncommitted", |_, dir| {
            std::fs::write(dir.join("README.md"), "changed").unwrap();
        }),
        ("unpushed", |fx, dir| {
            fx.commit(dir, "a.txt", "a", "local");
        }),
        ("stash", |fx, dir| {
            std::fs::write(dir.join("README.md"), "changed").unwrap();
            fx.git(dir, &["stash", "--quiet"]);
        }),
        ("directory gone", |fx, dir| {
            let repo = dir.parent().unwrap();
            let gone = fx.add_worktree(repo, "gone");
            std::fs::remove_dir_all(gone).unwrap();
        }),
    ];
    for (name, make) in cases {
        let fx = Fixture::new();
        let repo = fx.bare(&fx.remote("r"), "o", "r");
        make(&fx, &repo.join("main"));

        let output = drift_in(&fx).arg("repos").output().unwrap();

        assert_eq!(output.status.code(), Some(1), "{name}");
    }
}

#[test]
fn json_is_one_envelope_for_repos_and_an_array_for_bare_drift() {
    let fx = Fixture::new();
    let clone = fx.clone(&fx.remote("r"), "o", "r");
    std::fs::write(clone.join("new.txt"), "x").unwrap();

    let config = machine(&fx, &[]);

    let repos = parse_json(&stdout_with_code(
        drift_on(&fx, &config).args(["repos", "--json"]),
        1,
    ));
    let all = parse_json(&stdout_with_code(drift_on(&fx, &config).arg("--json"), 1));

    assert_eq!(repos["version"], 1);
    assert_eq!(repos["command"], "repos");
    assert_eq!(repos["data"][0]["owner"], "o");
    assert_eq!(repos["data"][0]["local_only"], true);
    let worktree = &repos["data"][0]["worktrees"][0];
    assert_eq!(worktree["status"]["states"][0], "untracked");
    assert_eq!(worktree["status"]["untracked"][0], "new.txt");
    assert_eq!(all[0], repos);
    assert_eq!(all[1]["command"], "dotfiles");
    assert_eq!(all[2]["command"], "software");
    assert_eq!(all.as_array().unwrap().len(), 3);
}

#[test]
fn filters_on_the_command_line() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    fx.clone(&remote, "tstapleton", "dotfiles");
    fx.clone(&remote, "acme", "api");

    let names = |args: &[&str]| -> Vec<String> {
        let json = parse_json(&stdout_of(
            drift_in(&fx).arg("repos").arg("--json").args(args),
        ));
        json["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                format!(
                    "{}/{}",
                    r["owner"].as_str().unwrap(),
                    r["name"].as_str().unwrap()
                )
            })
            .collect()
    };

    assert_eq!(names(&[]), ["acme/api", "tstapleton/dotfiles"]);
    assert_eq!(names(&["tstapleton"]), ["tstapleton/dotfiles"]);
    assert_eq!(names(&["api"]), ["acme/api"]);
    assert_eq!(
        names(&["acme/api", "dotfiles"]),
        ["acme/api", "tstapleton/dotfiles"]
    );
}

#[test]
fn unknown_or_invalid_filters_exit_2() {
    let fx = Fixture::new();
    fx.clone(&fx.remote("r"), "o", "r");

    let stderr = stderr_with_code(drift_in(&fx).args(["repos", "nope"]), 2);
    assert_eq!(stderr, "drift: no repo matches nope\n");

    let stderr = stderr_with_code(drift_in(&fx).args(["repos", "a/b/c"]), 2);
    assert!(stderr.contains("invalid filter \"a/b/c\""), "{stderr}");
}

#[test]
fn color_flag_overrides_detection() {
    let fx = Fixture::new();
    fx.clone(&fx.remote("r"), "o", "r");

    let always = stdout_of(drift_in(&fx).args(["--color", "always", "repos"]));
    let never = stdout_of(drift_in(&fx).args(["repos", "--color=never"]));
    let no_color_env = stdout_of(drift_in(&fx).arg("repos").env("NO_COLOR", "1"));

    assert!(always.contains("\u{1b}[32mclean"), "{always:?}");
    assert!(!never.contains('\u{1b}'), "{never:?}");
    assert!(!no_color_env.contains('\u{1b}'), "{no_color_env:?}");
}

#[test]
fn help_lists_exit_codes() {
    let stdout = stdout_of(drift().arg("--help"));
    assert!(stdout.contains("1  local-only work found"), "{stdout}");
}

fn write_config(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn config_in_home_sets_roots_exclude_and_max_listed() {
    let fx = Fixture::new();
    let remote = fx.remote("r");
    // A second root outside ~/code, plus a repo to exclude.
    let work = fx.home().join("work");
    std::fs::create_dir_all(work.join("acme")).unwrap();
    fx.git(
        &work.join("acme"),
        &["clone", "--quiet", common::path_str(&remote), "api"],
    );
    let clone = fx.clone(&remote, "o", "r");
    fx.clone(&remote, "o", "archived");
    for n in 1..=3 {
        std::fs::write(clone.join(format!("u{n}.txt")), "x").unwrap();
    }
    write_config(
        &fx.home().join(".config/drift/config.toml"),
        "[repos]\nroots = [\"~/code\", \"~/work\"]\nexclude = [\"o/archived\"]\nmax_listed = 1\n",
    );

    let stdout = stdout_with_code(drift_in(&fx).arg("repos"), 1);

    assert!(stdout.starts_with("acme\n  api\n"), "{stdout}");
    assert!(!stdout.contains("archived"), "{stdout}");
    assert!(stdout.contains("? u1.txt\n      +2 more\n"), "{stdout}");
}

#[test]
fn xdg_config_home_wins_over_home_and_the_flag_wins_over_both() {
    let fx = Fixture::new();
    fx.clone(&fx.remote("r"), "o", "r");
    let xdg = fx.home().join("xdg");
    write_config(
        &fx.home().join(".config/drift/config.toml"),
        "[repos]\nroots = [\"/does/not/exist/home\"]\n",
    );
    write_config(
        &xdg.join("drift/config.toml"),
        "[repos]\nroots = [\"/does/not/exist/xdg\"]\n",
    );
    let flag = fx.home().join("flag.toml");
    write_config(&flag, "[repos]\nroots = [\"~/code\"]\n");

    let stderr = stderr_with_code(drift_in(&fx).arg("repos").env("XDG_CONFIG_HOME", &xdg), 2);
    assert!(stderr.contains("/does/not/exist/xdg"), "{stderr}");

    drift_in(&fx)
        .args(["repos", "--config"])
        .arg(&flag)
        .env("XDG_CONFIG_HOME", &xdg)
        .assert()
        .code(0);
}

#[test]
fn missing_config_flag_file_is_an_error() {
    let fx = Fixture::new();
    let stderr = stderr_with_code(
        drift_in(&fx).args(["--config", "/does/not/exist.toml", "repos"]),
        2,
    );
    assert!(
        stderr.starts_with(
            "drift: could not read config file /does/not/exist.toml\n  caused by: No such file"
        ),
        "{stderr}"
    );
}

#[test]
fn unknown_config_key_is_an_error_naming_it() {
    let fx = Fixture::new();
    let path = fx.home().join(".config/drift/config.toml");
    write_config(&path, "[repos]\nroot = [\"~/code\"]\n");

    let stderr = stderr_with_code(drift_in(&fx).arg("repos"), 2);

    assert!(stderr.contains("invalid config file"), "{stderr}");
    assert!(stderr.contains("unknown field `root`"), "{stderr}");
}

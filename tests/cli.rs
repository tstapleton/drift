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
    type Setup = fn(&Fixture, &std::path::Path);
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

    let repos = parse_json(&stdout_with_code(
        drift_in(&fx).args(["repos", "--json"]),
        1,
    ));
    let all = parse_json(&stdout_with_code(drift_in(&fx).arg("--json"), 1));

    assert_eq!(repos["version"], 1);
    assert_eq!(repos["command"], "repos");
    assert_eq!(repos["data"][0]["owner"], "o");
    assert_eq!(repos["data"][0]["local_only"], true);
    let worktree = &repos["data"][0]["worktrees"][0];
    assert_eq!(worktree["status"]["states"][0], "untracked");
    assert_eq!(worktree["status"]["untracked"][0], "new.txt");
    assert_eq!(all, serde_json::json!([repos]));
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

fn write_config(path: &std::path::Path, text: &str) {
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

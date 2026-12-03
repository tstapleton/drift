//! The `software` check's "outdated" list: Brewfile packages with a newer
//! version, which part of the version changed, and for those on GitHub, a
//! link to their release notes.
//!
//! - `brew update` refreshes brew's index (the one brew exception to
//!   "drift reads").
//! - `brew outdated --json=v2` gives the versions.
//! - `brew info --json=v2` gives each package's download URL, which names
//!   its GitHub repo.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;

use crate::software::{Runner, SoftwareError, brew, short_name};

/// Brewfile packages with a newer version, in brew's order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outdated {
    pub formulae: Vec<Package>,
    pub casks: Vec<Package>,
}

impl Outdated {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.formulae.is_empty() && self.casks.is_empty()
    }
}

/// An outdated package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// As brew names it.
    pub name: String,
    /// Without brew's `_1` revision or a cask's `,build` part.
    pub installed: String,
    pub latest: String,
    /// Which part of the version changed; `None` when it isn't a number.
    pub bump: Option<Bump>,
    /// `https://github.com/<owner>/<repo>/releases`, when it comes from
    /// GitHub.
    pub releases_page: Option<String>,
}

/// Which part of a dotted version changed first: the first part is major,
/// the second minor, any later one patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bump {
    Major,
    Minor,
    Patch,
}

impl Bump {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Minor => "minor",
            Self::Patch => "patch",
        }
    }
}

/// The [`Bump`] from `installed` to `latest`. `None` when the first part
/// that differs isn't a number in both, such as a date version.
#[must_use]
pub fn bump(installed: &str, latest: &str) -> Option<Bump> {
    let numeric = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    let old: Vec<&str> = installed.split('.').collect();
    let new: Vec<&str> = latest.split('.').collect();
    let index = (0..old.len().max(new.len())).find(|&i| old.get(i) != new.get(i))?;
    // A part only one side has counts as 0, so 161.0 → 161.0.1 is a patch.
    let part = |parts: &Vec<&str>| numeric(parts.get(index).copied().unwrap_or("0"));
    if !(part(&old) && part(&new)) {
        return None;
    }
    Some(match index {
        0 => Bump::Major,
        1 => Bump::Minor,
        _ => Bump::Patch,
    })
}

/// Runs `brew update`. A failure doesn't stop the check: it returns brew's
/// reason, and the outdated list uses the index already on disk.
///
/// # Errors
///
/// Fails only when brew can't be run.
pub fn update(runner: &impl Runner) -> Result<Option<String>, SoftwareError> {
    let output = runner.run("brew", &["update".as_ref()])?;
    if output.success {
        return Ok(None);
    }
    let reason = output
        .stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map_or_else(|| "no reason given".to_owned(), str::to_owned);
    Ok(Some(reason.trim_start_matches("Error: ").to_owned()))
}

/// The Brewfile packages that `brew outdated` lists, with their GitHub
/// releases page when they have one.
///
/// # Errors
///
/// Fails when brew can't be run, a brew command fails, or brew's JSON
/// can't be read.
pub fn check(
    runner: &impl Runner,
    brewfile_formulae: &[String],
    brewfile_casks: &[String],
) -> Result<Outdated, SoftwareError> {
    let args: [&OsStr; 2] = ["outdated".as_ref(), "--json=v2".as_ref()];
    let json = brew(runner, &args)?;
    let (formulae, casks) = parse_outdated(&json).map_err(|source| bad("brew outdated", source))?;
    let formulae = in_brewfile(formulae, brewfile_formulae);
    let casks = in_brewfile(casks, brewfile_casks);

    let formula_urls = urls(runner, Kind::Formula, &formulae)?;
    let cask_urls = urls(runner, Kind::Cask, &casks)?;
    Ok(Outdated {
        formulae: packages(formulae, &formula_urls),
        casks: packages(casks, &cask_urls),
    })
}

/// Builds each [`Package`], with a releases page when its download URL is
/// on GitHub.
fn packages(versions: Vec<Versions>, urls: &HashMap<String, String>) -> Vec<Package> {
    versions
        .into_iter()
        .map(|v| {
            let releases_page = urls
                .get(short_name(&v.name))
                .and_then(|url| github_repo(url))
                .map(|(owner, repo)| format!("https://github.com/{owner}/{repo}/releases"));
            Package {
                bump: bump(&v.installed, &v.latest),
                name: v.name,
                installed: v.installed,
                latest: v.latest,
                releases_page,
            }
        })
        .collect()
}

fn bad(command: &str, source: serde_json::Error) -> SoftwareError {
    SoftwareError::BadOutput {
        command: format!("{command} --json=v2"),
        source,
    }
}

/// One entry of `brew outdated --json=v2`, versions already cleaned up.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Versions {
    name: String,
    installed: String,
    latest: String,
}

/// Reads `brew outdated --json=v2` into formulae and casks.
fn parse_outdated(json: &str) -> Result<(Vec<Versions>, Vec<Versions>), serde_json::Error> {
    #[derive(serde::Deserialize)]
    struct Report {
        #[serde(default)]
        formulae: Vec<Entry>,
        #[serde(default)]
        casks: Vec<Entry>,
    }
    #[derive(serde::Deserialize)]
    struct Entry {
        name: String,
        #[serde(default)]
        installed_versions: Vec<String>,
        current_version: String,
    }

    let report: Report = serde_json::from_str(json)?;
    let versions = |entries: Vec<Entry>| {
        entries
            .into_iter()
            .map(|entry| Versions {
                installed: entry
                    .installed_versions
                    .last()
                    .map_or_else(String::new, |v| clean_version(v).to_owned()),
                latest: clean_version(&entry.current_version).to_owned(),
                name: entry.name,
            })
            .collect()
    };
    Ok((versions(report.formulae), versions(report.casks)))
}

/// Drops brew's revision (`3.26.0_1`) and a cask's build (`4.99.0,245822`).
fn clean_version(version: &str) -> &str {
    let version = version.split(',').next().unwrap_or(version);
    match version.rsplit_once('_') {
        Some((base, revision))
            if !revision.is_empty() && revision.chars().all(|c| c.is_ascii_digit()) =>
        {
            base
        }
        _ => version,
    }
}

/// The entries the Brewfile lists, by short name.
fn in_brewfile(versions: Vec<Versions>, brewfile: &[String]) -> Vec<Versions> {
    let wanted: HashSet<&str> = brewfile.iter().map(|name| short_name(name)).collect();
    versions
        .into_iter()
        .filter(|v| wanted.contains(short_name(&v.name)))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Formula,
    Cask,
}

/// The download URLs of `packages`, by short name.
fn urls(
    runner: &impl Runner,
    kind: Kind,
    packages: &[Versions],
) -> Result<HashMap<String, String>, SoftwareError> {
    if packages.is_empty() {
        return Ok(HashMap::new());
    }
    let flag = match kind {
        Kind::Formula => "--formula",
        Kind::Cask => "--cask",
    };
    let mut args: Vec<&OsStr> = vec!["info".as_ref(), "--json=v2".as_ref(), flag.as_ref()];
    args.extend(packages.iter().map(|p| OsStr::new(&p.name)));
    let json = brew(runner, &args)?;
    parse_urls(&json).map_err(|source| bad(&format!("brew info {flag}"), source))
}

/// Reads `brew info --json=v2`: a formula's `urls.stable.url` and a cask's
/// `url`.
fn parse_urls(json: &str) -> Result<HashMap<String, String>, serde_json::Error> {
    #[derive(serde::Deserialize)]
    struct Info {
        #[serde(default)]
        formulae: Vec<Formula>,
        #[serde(default)]
        casks: Vec<Cask>,
    }
    #[derive(serde::Deserialize)]
    struct Formula {
        name: String,
        #[serde(default)]
        urls: Urls,
    }
    #[derive(serde::Deserialize, Default)]
    struct Urls {
        stable: Option<Stable>,
    }
    #[derive(serde::Deserialize)]
    struct Stable {
        url: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Cask {
        token: String,
        url: Option<String>,
    }

    let info: Info = serde_json::from_str(json)?;
    let formulae = info
        .formulae
        .into_iter()
        .filter_map(|f| Some((short_name(&f.name).to_owned(), f.urls.stable?.url?)));
    let casks = info
        .casks
        .into_iter()
        .filter_map(|c| Some((short_name(&c.token).to_owned(), c.url?)));
    Ok(formulae.chain(casks).collect())
}

/// `(owner, repo)` of a `https://github.com/<owner>/<repo>/...` URL.
fn github_repo(url: &str) -> Option<(&str, &str)> {
    let path = url.strip_prefix("https://github.com/")?;
    let mut parts = path.split('/');
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next()?;
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    (!repo.is_empty()).then_some((owner, repo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::software::Output;

    #[test]
    fn bump_is_the_first_part_that_changed() {
        assert_eq!(bump("2.0.1", "3.0.0"), Some(Bump::Major));
        assert_eq!(bump("0.26.1", "0.27.0"), Some(Bump::Minor));
        assert_eq!(bump("161.0", "161.0.1"), Some(Bump::Patch));
        assert_eq!(bump("158.0.8127.89", "158.0.8127.108"), Some(Bump::Patch));
        assert_eq!(bump("1.10", "1.9"), Some(Bump::Minor));
        assert_eq!(bump("2026-11-05", "2026-12-03"), None);
        assert_eq!(bump("1.0-beta", "1.0-rc"), None);
        assert_eq!(bump("1.2", "1.2"), None);
    }

    #[test]
    fn clean_version_drops_revisions_and_builds() {
        assert_eq!(clean_version("3.26.0_1"), "3.26.0");
        assert_eq!(clean_version("4.99.0,245822"), "4.99.0");
        assert_eq!(clean_version("2026-11-05"), "2026-11-05");
        assert_eq!(clean_version("1.0_beta"), "1.0_beta");
        assert_eq!(clean_version("0.38"), "0.38");
    }

    #[test]
    fn parse_outdated_reads_formulae_and_casks() {
        let json = r#"{
          "formulae": [
            {"name": "bacon", "installed_versions": ["3.25.0", "3.25.0_1"], "current_version": "3.26.0", "pinned": false, "pinned_version": null},
            {"name": "tstapleton/tap/drift", "installed_versions": ["0.1.0"], "current_version": "0.1.1"}
          ],
          "casks": [
            {"name": "docker-desktop", "installed_versions": ["4.99.0,245822"], "current_version": "4.101.0,247714"}
          ]
        }"#;
        let (formulae, casks) = parse_outdated(json).unwrap();
        let v = |name: &str, installed: &str, latest: &str| Versions {
            name: name.into(),
            installed: installed.into(),
            latest: latest.into(),
        };
        assert_eq!(
            formulae,
            [
                v("bacon", "3.25.0", "3.26.0"),
                v("tstapleton/tap/drift", "0.1.0", "0.1.1")
            ]
        );
        assert_eq!(casks, [v("docker-desktop", "4.99.0", "4.101.0")]);
        assert!(parse_outdated("nope").is_err());
    }

    #[test]
    fn in_brewfile_matches_short_names() {
        let v = |name: &str| Versions {
            name: name.into(),
            installed: "1".into(),
            latest: "2".into(),
        };
        let kept = in_brewfile(
            vec![v("tstapleton/tap/drift"), v("ca-certificates"), v("bat")],
            &["drift".into(), "bat".into()],
        );
        let names: Vec<&str> = kept.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["tstapleton/tap/drift", "bat"]);
    }

    #[test]
    fn parse_urls_reads_formula_and_cask_urls() {
        let json = r#"{
          "formulae": [
            {"name": "bat", "urls": {"stable": {"url": "https://github.com/sharkdp/bat/archive/refs/tags/v0.27.0.tar.gz"}}},
            {"name": "nourl", "urls": {}}
          ],
          "casks": [
            {"token": "docker/tap/sbx", "url": "https://github.com/docker/sbx-releases/releases/download/v0.55.0/x.dmg"},
            {"token": "nourl"}
          ]
        }"#;
        let urls = parse_urls(json).unwrap();
        assert_eq!(urls.len(), 2);
        assert!(urls["bat"].starts_with("https://github.com/sharkdp/bat/"));
        assert!(urls["sbx"].starts_with("https://github.com/docker/sbx-releases/"));
    }

    #[test]
    fn packages_link_github_releases_pages() {
        let v = |name: &str| Versions {
            name: name.into(),
            installed: "1.0".into(),
            latest: "1.1".into(),
        };
        let urls = HashMap::from([
            (
                "bat".to_owned(),
                "https://github.com/sharkdp/bat/archive/v1.1.tar.gz".to_owned(),
            ),
            (
                "git".to_owned(),
                "https://mirrors.edge.kernel.org/git-1.1.tar.xz".to_owned(),
            ),
        ]);
        let packages = packages(vec![v("bat"), v("git"), v("nourl")], &urls);
        let pages: Vec<Option<&str>> = packages
            .iter()
            .map(|p| p.releases_page.as_deref())
            .collect();
        assert_eq!(
            pages,
            [Some("https://github.com/sharkdp/bat/releases"), None, None]
        );
        assert_eq!(packages[0].bump, Some(Bump::Minor));
    }

    #[test]
    fn github_repo_reads_owner_and_repo() {
        assert_eq!(
            github_repo("https://github.com/sharkdp/bat/archive/refs/tags/v0.27.0.tar.gz"),
            Some(("sharkdp", "bat"))
        );
        assert_eq!(
            github_repo("https://github.com/mas-cli/mas.git"),
            Some(("mas-cli", "mas"))
        );
        assert_eq!(
            github_repo("https://mirrors.edge.kernel.org/git.tar.xz"),
            None
        );
        assert_eq!(github_repo("https://github.com/"), None);
    }

    #[test]
    fn update_failure_is_a_reason_not_an_error() {
        struct Fails;
        impl Runner for Fails {
            fn run(&self, _: &str, _: &[&OsStr]) -> Result<Output, SoftwareError> {
                Ok(Output {
                    success: false,
                    stdout: String::new(),
                    stderr: "\nError: Failed to download https://example.com\nmore\n".into(),
                })
            }
        }
        assert_eq!(
            update(&Fails).unwrap().as_deref(),
            Some("Failed to download https://example.com")
        );
    }
}

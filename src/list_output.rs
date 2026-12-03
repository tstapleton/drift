//! The text output of the `dotfiles` and `software` checks: a "not tracked"
//! list (on this machine, not in the repo) and a "not applied" list (in the
//! repo, not on this machine), plus an "outdated" list for `software`.
//!
//! Like [`crate::output::render`], these always write ANSI color codes and
//! leave stripping them to `anstream`.

use std::fmt::Write as _;
use std::path::Path;

use anstyle::Style;

use crate::dotfiles::{DotfilesReport, LinkState, UntrackedKind};
use crate::fs::tilde;
use crate::outdated::{Bump, Package};
use crate::output::{BOLD, CYAN, DIM, GREEN, RED, YELLOW, pad, width};
use crate::software::SoftwareReport;

const INDENT: &str = "  ";

/// One entry of a list: the text, its color, an optional note (dim unless
/// set otherwise), and dim detail lines indented under it.
struct Item {
    text: String,
    style: Style,
    note: String,
    note_style: Style,
    details: Vec<String>,
}

impl Item {
    fn new(text: String, style: Style) -> Self {
        Self {
            text,
            style,
            note: String::new(),
            note_style: DIM,
            details: Vec::new(),
        }
    }

    fn note(mut self, note: String) -> Self {
        self.note = note;
        self
    }

    /// A note that carries its own styling, not dim.
    fn styled_note(mut self, note: String) -> Self {
        self.note = note;
        self.note_style = Style::new();
        self
    }

    fn details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }
}

/// The `dotfiles` check: untracked paths under `~` (and files in the way
/// of a link), then links that are missing or point elsewhere.
#[must_use]
pub fn render_dotfiles(report: &DotfilesReport) -> String {
    let home = &report.home;
    let not_tracked = report
        .not_tracked
        .iter()
        .map(|untracked| {
            let path = tilde(&home.join(&untracked.path), home);
            match untracked.kind {
                UntrackedKind::File => Item::new(path, YELLOW),
                UntrackedKind::Dir => Item::new(format!("{path}/"), YELLOW),
                UntrackedKind::InTheWay => {
                    Item::new(path, YELLOW).note("file in the way of the repo's link".into())
                }
            }
        })
        .collect();
    let not_applied = report
        .not_applied
        .iter()
        .map(|link| {
            let path = tilde(&home.join(&link.path), home);
            match &link.state {
                LinkState::Missing => Item::new(path, CYAN).note("missing link".into()),
                LinkState::Elsewhere { target } => {
                    Item::new(path, CYAN).note(format!("links to {}", tilde(target, home)))
                }
            }
        })
        .collect();

    // Only untracked files. A file in the way can't be adopted: the repo
    // already has one. A folder is listed whole, so look inside it first.
    let adoptable: Vec<String> = report
        .not_tracked
        .iter()
        .filter(|untracked| untracked.kind == UntrackedKind::File)
        .map(|untracked| home_word(&untracked.path))
        .collect();
    let hints = if adoptable.is_empty() {
        Vec::new()
    } else {
        vec![format!(
            "to add: drift dotfiles adopt {}",
            adoptable.join(" ")
        )]
    };
    render(
        &[
            Section::new("not tracked", not_tracked).hints(hints),
            Section::new("not applied", not_applied),
        ],
        None,
    )
}

/// `~/<path>` as one shell word, quoted after the `~/` when needed so the
/// shell still expands `~`.
fn home_word(path: &Path) -> String {
    let path = path.display().to_string();
    let plain = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-+/@%,:=".contains(c));
    if plain {
        format!("~/{path}")
    } else {
        format!("~/'{}'", path.replace('\'', r"'\''"))
    }
}

/// The `software` check: untracked formulae, casks and apps, with the
/// commands that add the brew ones to the Brewfile, then Brewfile entries
/// that aren't installed, then those with a newer version. A failed
/// `brew update` is the last line.
#[must_use]
pub fn render_software(report: &SoftwareReport) -> String {
    let tracked = &report.not_tracked;
    let mut not_tracked: Vec<Item> = Vec::new();
    not_tracked.extend(brewfile_items(&tracked.formulae, &tracked.casks, YELLOW));
    not_tracked.extend(tracked.apps.iter().map(|app| {
        let item = Item::new(app.name(), YELLOW);
        if app.app_store {
            item.note("App Store".into())
        } else {
            item
        }
    }));
    let applied = &report.not_applied;
    let not_applied = brewfile_items(&applied.formulae, &applied.casks, CYAN).collect();

    // brew bundle add keeps the Brewfile's comments and order, unlike dump.
    let mut hints = Vec::new();
    if !tracked.formulae.is_empty() {
        hints.push(format!(
            "to add: brew bundle add {}",
            tracked.formulae.join(" ")
        ));
    }
    if !tracked.casks.is_empty() {
        hints.push(format!(
            "to add: brew bundle add --cask {}",
            tracked.casks.join(" ")
        ));
    }

    let outdated = &report.outdated;
    let outdated_items = outdated_items(&outdated.formulae, &outdated.casks);
    let update_hint = if outdated_items.is_empty() {
        Vec::new()
    } else {
        vec!["to update: brew upgrade".to_owned()]
    };
    let warning = report
        .update_error
        .as_ref()
        .map(|reason| format!("brew update failed: {reason}; outdated uses brew's cached data"));
    render(
        &[
            Section::new("not tracked", not_tracked).hints(hints),
            Section::new("not applied", not_applied),
            Section::new("outdated", outdated_items).hints(update_hint),
        ],
        warning.as_deref(),
    )
}

/// `brew "bat"  minor  0.26.1 → 0.27.0`, with the bump lined up, and the
/// releases page under it for packages on GitHub. The bump and versions
/// are bold for major, plain for minor, and dim for patch.
fn outdated_items(formulae: &[Package], casks: &[Package]) -> Vec<Item> {
    let packages = formulae
        .iter()
        .map(|p| (format!("brew {:?}", p.name), p))
        .chain(casks.iter().map(|p| (format!("cask {:?}", p.name), p)));
    packages
        .map(|(text, p)| {
            let style = match p.bump {
                Some(Bump::Major) => BOLD,
                Some(Bump::Minor) | None => Style::new(),
                Some(Bump::Patch) => DIM,
            };
            let bump = pad(p.bump.map_or("", Bump::name), 5);
            let note = format!("{style}{bump}  {} → {}{style:#}", p.installed, p.latest);
            Item::new(text, CYAN)
                .styled_note(note)
                .details(p.releases_page.iter().cloned().collect())
        })
        .collect()
}

/// Formulae and casks as the Brewfile writes them: `brew "bat"`,
/// `cask "zed"`.
fn brewfile_items<'a>(
    formulae: &'a [String],
    casks: &'a [String],
    style: Style,
) -> impl Iterator<Item = Item> + 'a {
    let formulae = formulae
        .iter()
        .map(move |name| Item::new(format!("brew {name:?}"), style));
    let casks = casks
        .iter()
        .map(move |name| Item::new(format!("cask {name:?}"), style));
    formulae.chain(casks)
}

/// A list under a heading, with `hints` (commands to run) at its end.
struct Section {
    heading: &'static str,
    items: Vec<Item>,
    hints: Vec<String>,
}

impl Section {
    fn new(heading: &'static str, items: Vec<Item>) -> Self {
        Self {
            heading,
            items,
            hints: Vec::new(),
        }
    }

    fn hints(mut self, hints: Vec<String>) -> Self {
        self.hints = hints;
        self
    }
}

/// Each list under a bold heading, left out when empty, or "clean" when
/// all are. `warning`, when given, is the last line.
fn render(sections: &[Section], warning: Option<&str>) -> String {
    let mut out = String::new();
    // Writing to a String can't fail.
    if sections.iter().all(|section| section.items.is_empty()) {
        let _ = writeln!(out, "{GREEN}clean{GREEN:#}");
    }
    let text_width = sections
        .iter()
        .flat_map(|section| &section.items)
        .filter(|item| !item.note.is_empty())
        .map(|item| width(&item.text))
        .max()
        .unwrap_or(0);

    for section in sections.iter().filter(|section| !section.items.is_empty()) {
        let _ = writeln!(out, "{BOLD}{}{BOLD:#}", section.heading);
        for Item {
            text,
            style,
            note,
            note_style,
            details,
        } in &section.items
        {
            let _ = if note.is_empty() {
                writeln!(out, "{INDENT}{style}{text}{style:#}")
            } else {
                let gap = pad("", text_width.saturating_sub(width(text)) + 2);
                writeln!(
                    out,
                    "{INDENT}{style}{text}{style:#}{gap}{note_style}{note}{note_style:#}"
                )
            };
            for detail in details {
                let _ = writeln!(out, "{INDENT}{INDENT}{DIM}{detail}{DIM:#}");
            }
        }
        for hint in &section.hints {
            let _ = writeln!(out, "{INDENT}{DIM}{hint}{DIM:#}");
        }
    }
    if let Some(warning) = warning {
        let _ = writeln!(out, "{RED}{warning}{RED:#}");
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::outdated::Outdated;
    use crate::software::{NotApplied, NotTracked};
    use crate::test_support::{dotfiles, software};

    fn plain(text: &str) -> String {
        anstream::adapter::strip_str(text).to_string()
    }

    #[test]
    fn dotfiles_lists() {
        insta::assert_snapshot!(plain(&render_dotfiles(&dotfiles())));
    }

    #[test]
    fn software_lists() {
        insta::assert_snapshot!(plain(&render_software(&software())));
    }

    #[test]
    fn nothing_to_show_is_clean() {
        let mut report = dotfiles();
        report.not_tracked.clear();
        report.not_applied.clear();
        assert_eq!(render_dotfiles(&report), "\u{1b}[32mclean\u{1b}[0m\n");

        let mut report = SoftwareReport {
            brewfile: PathBuf::new(),
            not_tracked: NotTracked::default(),
            not_applied: NotApplied::default(),
            outdated: Outdated::default(),
            update_error: None,
        };
        assert_eq!(plain(&render_software(&report)), "clean\n");

        report.update_error = Some("offline".into());
        assert_eq!(
            plain(&render_software(&report)),
            "clean\nbrew update failed: offline; outdated uses brew's cached data\n"
        );
    }

    #[test]
    fn only_the_list_with_items_is_shown() {
        let mut report = software();
        report.not_tracked = NotTracked::default();
        report.outdated = Outdated::default();
        assert_eq!(
            plain(&render_software(&report)),
            "not applied\n  brew \"jq\"\n  cask \"zed\"\n"
        );
    }

    #[test]
    fn adopt_hint_leaves_out_folders() {
        let mut report = dotfiles();
        report
            .not_tracked
            .retain(|untracked| untracked.kind == UntrackedKind::Dir);
        report.not_applied.clear();
        assert_eq!(plain(&render_dotfiles(&report)), "not tracked\n  ~/.aws/\n");
    }

    #[test]
    fn adopt_hint_quotes_paths_that_need_it() {
        assert_eq!(home_word(Path::new(".config/zed")), "~/.config/zed");
        assert_eq!(home_word(Path::new("My Notes")), "~/'My Notes'");
        assert_eq!(home_word(Path::new("it's")), r"~/'it'\''s'");
    }

    #[test]
    fn colors() {
        let text = render_dotfiles(&dotfiles());
        assert!(text.contains("\u{1b}[33m~/.aws/"), "{text:?}");
        assert!(text.contains("\u{1b}[36m~/.vimrc"), "{text:?}");
        assert!(text.contains("\u{1b}[1mnot tracked"), "{text:?}");
    }

    #[test]
    fn outdated_bumps_and_versions_are_bold_plain_or_dim() {
        let text = render_software(&software());
        let line = |name: &str| {
            text.lines()
                .find(|line| line.contains(name))
                .unwrap_or_default()
                .to_owned()
        };
        // sbx: major, bold.
        assert!(
            line("\"sbx\"").contains("\u{1b}[1mmajor  0.54.1 → 1.0.0\u{1b}[0m"),
            "{text:?}"
        );
        // git: patch, dim.
        assert!(
            line("\"git\"").contains("\u{1b}[2mpatch  2.56.0 → 2.56.1\u{1b}[0m"),
            "{text:?}"
        );
        // bat: minor, plain.
        let bat = line("\"bat\"");
        assert!(bat.ends_with("minor  0.26.1 → 0.27.0"), "{bat:?}");
        // The link under it is dim.
        assert!(
            text.contains("\u{1b}[2mhttps://github.com/sharkdp/bat/releases"),
            "{text:?}"
        );
    }

    #[test]
    fn no_line_ends_in_whitespace() {
        for text in [
            plain(&render_dotfiles(&dotfiles())),
            plain(&render_software(&software())),
        ] {
            for line in text.lines() {
                assert_eq!(line, line.trim_end(), "{text}");
            }
        }
    }
}

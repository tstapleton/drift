//! The text output of the `dotfiles` and `software` checks: a "not tracked"
//! list (on this machine, not in the repo) and a "not applied" list (in the
//! repo, not on this machine).
//!
//! Like [`crate::output::render`], these always write ANSI color codes and
//! leave stripping them to `anstream`.

use std::fmt::Write as _;
use std::path::Path;

use anstyle::Style;

use crate::dotfiles::{DotfilesReport, LinkState, UntrackedKind};
use crate::output::{BOLD, CYAN, DIM, GREEN, YELLOW, pad, width};
use crate::software::SoftwareReport;

const INDENT: &str = "  ";

/// One line of a list: the text, its color, and an optional dim note.
struct Item {
    text: String,
    style: Style,
    note: String,
}

impl Item {
    fn new(text: String, style: Style) -> Self {
        Self {
            text,
            style,
            note: String::new(),
        }
    }

    fn note(mut self, note: String) -> Self {
        self.note = note;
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

    // A file in the way can't be adopted: the repo already has one.
    let adoptable: Vec<String> = report
        .not_tracked
        .iter()
        .filter(|untracked| untracked.kind != UntrackedKind::InTheWay)
        .map(|untracked| home_word(&untracked.path))
        .collect();
    let hints = if adoptable.is_empty() {
        Vec::new()
    } else {
        vec![format!("drift dotfiles adopt {}", adoptable.join(" "))]
    };
    render(not_tracked, not_applied, &hints)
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
/// that aren't installed.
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
        hints.push(format!("brew bundle add {}", tracked.formulae.join(" ")));
    }
    if !tracked.casks.is_empty() {
        hints.push(format!(
            "brew bundle add --cask {}",
            tracked.casks.join(" ")
        ));
    }
    render(not_tracked, not_applied, &hints)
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

/// The two lists, each under a bold heading and left out when empty, with
/// `hints` (commands to run) at the end of "not tracked". "clean" when both
/// are empty.
fn render(not_tracked: Vec<Item>, not_applied: Vec<Item>, hints: &[String]) -> String {
    if not_tracked.is_empty() && not_applied.is_empty() {
        return format!("{GREEN}clean{GREEN:#}\n");
    }
    let text_width = not_tracked
        .iter()
        .chain(&not_applied)
        .filter(|item| !item.note.is_empty())
        .map(|item| width(&item.text))
        .max()
        .unwrap_or(0);

    let mut out = String::new();
    for (heading, items) in [("not tracked", not_tracked), ("not applied", not_applied)] {
        if items.is_empty() {
            continue;
        }
        // Writing to a String can't fail.
        let _ = writeln!(out, "{BOLD}{heading}{BOLD:#}");
        for Item { text, style, note } in &items {
            let _ = if note.is_empty() {
                writeln!(out, "{INDENT}{style}{text}{style:#}")
            } else {
                let gap = pad("", text_width.saturating_sub(width(text)) + 2);
                writeln!(out, "{INDENT}{style}{text}{style:#}{gap}{DIM}{note}{DIM:#}")
            };
        }
        if heading == "not tracked" {
            for hint in hints {
                let _ = writeln!(out, "{INDENT}{DIM}to add: {hint}{DIM:#}");
            }
        }
    }
    out
}

/// `path` with `home` written as `~`.
pub(crate) fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::dotfiles::{Link, Untracked};
    use crate::software::{App, NotApplied, NotTracked};

    fn plain(text: &str) -> String {
        anstream::adapter::strip_str(text).to_string()
    }

    fn dotfiles() -> DotfilesReport {
        let untracked = |path: &str, kind| Untracked {
            path: path.into(),
            kind,
        };
        DotfilesReport {
            repo: "/Users/t/code/tstapleton/dotfiles".into(),
            home: "/Users/t".into(),
            not_tracked: vec![
                untracked(".aws", UntrackedKind::Dir),
                untracked(".config/zed/keymap.json", UntrackedKind::File),
                untracked(".gitconfig", UntrackedKind::InTheWay),
            ],
            not_applied: vec![
                Link {
                    path: ".vimrc".into(),
                    state: LinkState::Missing,
                },
                Link {
                    path: ".zshrc".into(),
                    state: LinkState::Elsewhere {
                        target: "/Users/t/old/.zshrc".into(),
                    },
                },
            ],
        }
    }

    fn software() -> SoftwareReport {
        SoftwareReport {
            brewfile: "/Users/t/code/tstapleton/dotfiles/Brewfile".into(),
            not_tracked: NotTracked {
                formulae: vec!["llm".into(), "oven-sh/bun/bun".into()],
                casks: vec!["slack".into()],
                apps: vec![
                    App {
                        path: "/Applications/Loose.app".into(),
                        app_store: false,
                    },
                    App {
                        path: "/Applications/Things3.app".into(),
                        app_store: true,
                    },
                ],
            },
            not_applied: NotApplied {
                formulae: vec!["jq".into()],
                casks: vec!["zed".into()],
            },
        }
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

        let report = SoftwareReport {
            brewfile: PathBuf::new(),
            not_tracked: NotTracked::default(),
            not_applied: NotApplied::default(),
        };
        assert_eq!(plain(&render_software(&report)), "clean\n");
    }

    #[test]
    fn only_the_list_with_items_is_shown() {
        let mut report = software();
        report.not_tracked = NotTracked::default();
        assert_eq!(
            plain(&render_software(&report)),
            "not applied\n  brew \"jq\"\n  cask \"zed\"\n"
        );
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

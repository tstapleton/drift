//! The tree view of a `repos` check.
//!
//! [`render`] always writes ANSI color codes. The caller prints through
//! `anstream`, which strips them when stdout isn't a terminal, `NO_COLOR` is
//! set, or color is turned off.

use std::fmt::Write as _;
use std::path::Path;

use anstyle::{AnsiColor, Style};

use crate::status::{RepoReport, State, WorktreeReport, WorktreeStatus};

/// What the tree view needs besides the reports.
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    /// The current time in seconds since the Unix epoch, for relative times.
    /// Injected so tests are stable.
    pub now: i64,
    /// How many untracked files or commits to list under a worktree before
    /// "+N more".
    pub max_listed: usize,
}

pub(crate) const BOLD: Style = Style::new().bold();
pub(crate) const DIM: Style = Style::new().dimmed();
pub(crate) const RED: Style = fg(AnsiColor::Red);
pub(crate) const YELLOW: Style = fg(AnsiColor::Yellow);
pub(crate) const MAGENTA: Style = fg(AnsiColor::Magenta);
pub(crate) const CYAN: Style = fg(AnsiColor::Cyan);
pub(crate) const GREEN: Style = fg(AnsiColor::Green);

const fn fg(color: AnsiColor) -> Style {
    Style::new().fg_color(Some(anstyle::Color::Ansi(color)))
}

/// The `[name]` line that bare `drift` prints above each check.
#[must_use]
pub fn header(name: &str) -> String {
    format!("{BOLD}[{name}]{BOLD:#}\n")
}

/// Space between columns.
const GAP: usize = 2;
const REPO_INDENT: usize = 2;
const WORKTREE_INDENT: usize = 4;
const ITEM_INDENT: usize = 6;

/// One line of the tree, before column widths are known.
enum Row {
    Owner(String),
    Repo {
        name: String,
        notes: Vec<(String, Style)>,
    },
    Worktree {
        label: String,
        states: String,
        style: Style,
        time: String,
    },
    Item(String),
}

/// The tree view: repos grouped by owner, one line per worktree, with
/// untracked files and unpushed commits listed under it. "no repos" when
/// there are none.
#[must_use]
pub fn render(reports: &[RepoReport], options: &RenderOptions) -> String {
    if reports.is_empty() {
        return format!("{DIM}no repos{DIM:#}\n");
    }
    let rows = rows(reports, options);

    let label_width = rows
        .iter()
        .filter_map(|row| match row {
            Row::Repo { name, .. } => Some(REPO_INDENT + width(name)),
            Row::Worktree { label, .. } => Some(WORKTREE_INDENT + width(label)),
            Row::Owner(_) | Row::Item(_) => None,
        })
        .max()
        .unwrap_or(0)
        + GAP;
    let states_width = rows
        .iter()
        .filter_map(|row| match row {
            Row::Worktree { states, .. } => Some(width(states)),
            _ => None,
        })
        .max()
        .unwrap_or(0)
        + GAP;

    let mut out = String::new();
    for row in &rows {
        // Writing to a String can't fail.
        let _ = match row {
            Row::Owner(owner) => writeln!(out, "{BOLD}{owner}{BOLD:#}"),
            Row::Repo { name, notes } => {
                let mut line = format!("{:REPO_INDENT$}{name}", "");
                if !notes.is_empty() {
                    let notes: Vec<String> = notes
                        .iter()
                        .map(|(text, style)| format!("{style}{text}{style:#}"))
                        .collect();
                    line = pad(&line, label_width) + &notes.join(", ");
                }
                writeln!(out, "{line}")
            }
            Row::Worktree {
                label,
                states,
                style,
                time,
            } => {
                let label = pad(&format!("{:WORKTREE_INDENT$}{label}", ""), label_width);
                let mut line = format!("{label}{style}{states}{style:#}");
                if !time.is_empty() {
                    let gap = states_width.saturating_sub(width(states));
                    let _ = write!(line, "{:gap$}{DIM}{time}{DIM:#}", "");
                }
                writeln!(out, "{line}")
            }
            Row::Item(text) => writeln!(out, "{:ITEM_INDENT$}{DIM}{text}{DIM:#}", ""),
        };
    }
    out
}

fn rows(reports: &[RepoReport], options: &RenderOptions) -> Vec<Row> {
    // Group by owner even when several roots have the same owner.
    let mut sorted: Vec<&RepoReport> = reports.iter().collect();
    sorted.sort_by(|a, b| a.owner.cmp(&b.owner));

    let mut rows = Vec::new();
    let mut owner: Option<&str> = None;
    for report in sorted {
        if owner != Some(report.owner.as_str()) {
            owner = Some(&report.owner);
            rows.push(Row::Owner(report.owner.clone()));
        }
        rows.push(Row::Repo {
            name: report.name.clone(),
            notes: repo_notes(report),
        });
        let default = report.default_branch.as_ref().map(|d| d.name.as_str());
        for worktree in &report.worktrees {
            worktree_rows(&mut rows, worktree, default, options);
        }
    }
    rows
}

fn repo_notes(report: &RepoReport) -> Vec<(String, Style)> {
    let mut notes = Vec::new();
    if let Some(reason) = &report.fetch_error {
        notes.push((
            format!("fetch failed ({})", short_fetch_reason(reason)),
            RED,
        ));
    }
    if report.stash_count > 0 {
        notes.push((format!("stash {}", report.stash_count), YELLOW));
    }
    notes
}

fn worktree_rows(
    rows: &mut Vec<Row>,
    worktree: &WorktreeReport,
    default: Option<&str>,
    options: &RenderOptions,
) {
    let mut label = worktree
        .branch
        .clone()
        .unwrap_or_else(|| dir_name(&worktree.path));
    if worktree.branch.is_some() && worktree.branch.as_deref() == default {
        label.push_str(" *");
    }

    let Some(status) = &worktree.status else {
        rows.push(Row::Worktree {
            label,
            states: "directory gone".to_owned(),
            style: YELLOW,
            time: String::new(),
        });
        return;
    };

    rows.push(Row::Worktree {
        label,
        states: states_text(status),
        style: status.states.first().map_or(GREEN, |s| state_style(*s)),
        time: status
            .last_commit
            .map_or_default(|then| relative_time(options.now, then)),
    });

    let untracked = status.untracked.iter().map(|path| format!("? {path}"));
    push_capped(rows, untracked, options.max_listed);
    let commits = status.unpushed.iter().map(|commit| {
        let short: String = commit.hash.chars().take(7).collect();
        format!("{short} {}", commit.subject)
    });
    push_capped(rows, commits, options.max_listed);
}

/// Adds up to `max` items, then "+N more" for the rest.
fn push_capped(rows: &mut Vec<Row>, items: impl ExactSizeIterator<Item = String>, max: usize) {
    let total = items.len();
    rows.extend(items.take(max).map(Row::Item));
    if total > max {
        rows.push(Row::Item(format!("+{} more", total - max)));
    }
}

fn states_text(status: &WorktreeStatus) -> String {
    let labels: Vec<String> = status
        .states
        .iter()
        .map(|state| match state {
            State::Conflict => "conflict".to_owned(),
            State::Uncommitted => "uncommitted".to_owned(),
            State::Untracked => "untracked".to_owned(),
            State::Unpushed => format!("unpushed {}", status.unpushed.len()),
            State::Behind => format!("behind {}", status.behind),
            State::UpstreamGone => "upstream gone".to_owned(),
            State::NoUpstream => "no upstream".to_owned(),
            State::Detached => "detached".to_owned(),
            State::Clean => "clean".to_owned(),
        })
        .collect();
    labels.join(", ")
}

fn state_style(state: State) -> Style {
    match state {
        State::Conflict => RED,
        State::Uncommitted | State::Untracked => YELLOW,
        State::Unpushed | State::UpstreamGone => MAGENTA,
        State::Behind | State::NoUpstream | State::Detached => CYAN,
        State::Clean => GREEN,
    }
}

/// How long ago `then` was, relative to `now` (both seconds since the Unix
/// epoch): `just now`, `5m ago`, `4h ago`, `2d ago`, `3w ago`, `5mo ago`,
/// `2y ago`.
fn relative_time(now: i64, then: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    const WEEK: i64 = 7 * DAY;
    const MONTH: i64 = 30 * DAY;
    const YEAR: i64 = 365 * DAY;

    let age = now.saturating_sub(then);
    let (count, unit) = if age < MINUTE {
        return "just now".to_owned();
    } else if age < HOUR {
        (age / MINUTE, "m")
    } else if age < DAY {
        (age / HOUR, "h")
    } else if age < WEEK {
        (age / DAY, "d")
    } else if age < MONTH {
        (age / WEEK, "w")
    } else if age < YEAR {
        (age / MONTH, "mo")
    } else {
        (age / YEAR, "y")
    };
    format!("{count}{unit} ago")
}

/// A short label for a fetch failure reason, for the tree view. JSON keeps
/// the full reason.
fn short_fetch_reason(reason: &str) -> &str {
    const OFFLINE: &[&str] = &[
        "Could not resolve host",
        "Operation timed out",
        "Network is unreachable",
    ];
    const AUTH: &[&str] = &[
        "Permission denied",
        "Authentication failed",
        "could not read Username",
        "Host key verification failed",
    ];
    if OFFLINE.iter().any(|s| reason.contains(s)) {
        "offline"
    } else if AUTH.iter().any(|s| reason.contains(s)) {
        "auth"
    } else {
        reason
    }
}

/// Display width, counted in characters. Good enough for the names drift
/// shows; wide (CJK) characters would misalign by one column each.
pub(crate) fn width(text: &str) -> usize {
    text.chars().count()
}

pub(crate) fn pad(text: &str, to: usize) -> String {
    format!("{text}{:1$}", "", to.saturating_sub(width(text)))
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_support::{DAY, HOUR, MINUTE, NOW, edge_cases, repo, spec_example};

    fn options() -> RenderOptions {
        RenderOptions {
            now: NOW,
            max_listed: 5,
        }
    }

    fn plain(text: &str) -> String {
        anstream::adapter::strip_str(text).to_string()
    }

    #[test]
    fn tree_for_the_spec_example() {
        insta::assert_snapshot!(plain(&render(&spec_example(), &options())));
    }

    #[test]
    fn tree_edge_cases() {
        insta::assert_snapshot!(plain(&render(&edge_cases(), &options())));
    }

    #[test]
    fn tree_colors() {
        // Escape codes made visible: each style starts with ESC[...m and
        // ends with ESC[0m.
        let text = render(&spec_example(), &options()).replace('\u{1b}', "␛");
        insta::assert_snapshot!(text);
    }

    #[test]
    fn no_repos_says_so() {
        assert_eq!(plain(&render(&[], &options())), "no repos\n");
    }

    #[test]
    fn owners_are_grouped_across_roots() {
        let reports = vec![
            repo("b", "one", vec![]),
            repo("a", "two", vec![]),
            repo("b", "three", vec![]),
        ];
        assert_eq!(
            plain(&render(&reports, &options())),
            "a\n  two\nb\n  one\n  three\n"
        );
    }

    #[test]
    fn no_line_ends_in_whitespace() {
        for reports in [spec_example(), edge_cases()] {
            let text = plain(&render(&reports, &options()));
            for line in text.lines() {
                assert_eq!(line, line.trim_end(), "trailing whitespace");
            }
        }
    }

    #[test]
    fn relative_time_picks_the_largest_whole_unit() {
        let cases = [
            (0, "just now"),
            (59, "just now"),
            (MINUTE, "1m ago"),
            (59 * MINUTE, "59m ago"),
            (HOUR, "1h ago"),
            (23 * HOUR + 59 * MINUTE, "23h ago"),
            (DAY, "1d ago"),
            (6 * DAY, "6d ago"),
            (7 * DAY, "1w ago"),
            (29 * DAY, "4w ago"),
            (30 * DAY, "1mo ago"),
            (364 * DAY, "12mo ago"),
            (365 * DAY, "1y ago"),
            (3 * 365 * DAY, "3y ago"),
        ];
        for (age, expected) in cases {
            assert_eq!(relative_time(NOW, NOW - age), expected, "age {age}s");
        }
    }

    #[test]
    fn relative_time_in_the_future_is_just_now() {
        // Clock skew between machines can put a commit slightly ahead.
        assert_eq!(relative_time(NOW, NOW + HOUR), "just now");
    }

    #[test]
    fn short_fetch_reason_names_offline_and_auth() {
        let offline = [
            "Could not resolve hostname github.com: nodename nor servname provided, or not known",
            "unable to access 'https://github.com/o/r/': Could not resolve host: github.com",
            "connect to host github.com port 22: Operation timed out",
            "connect to host github.com port 22: Network is unreachable",
        ];
        for reason in offline {
            assert_eq!(short_fetch_reason(reason), "offline", "{reason}");
        }
        let auth = [
            "git@github.com: Permission denied (publickey).",
            "Authentication failed for 'https://github.com/o/r/'",
            "could not read Username for 'https://github.com': terminal prompts disabled",
            "Host key verification failed.",
        ];
        for reason in auth {
            assert_eq!(short_fetch_reason(reason), "auth", "{reason}");
        }
    }

    #[test]
    fn short_fetch_reason_keeps_anything_else() {
        let reason = "'/tmp/r.git' does not appear to be a git repository";
        assert_eq!(short_fetch_reason(reason), reason);
    }
}

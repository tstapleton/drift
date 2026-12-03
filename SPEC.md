# drift: spec

Status: in progress, 2026-12-03

## Purpose

Answer one question: **how has this machine drifted from where it should be?**

It drifts two ways:

- **Local-only**: what exists on this machine but nowhere else. Before switching machines, deleting a worktree, or wiping a laptop, show every piece of local work that only exists here: uncommitted edits, untracked files, unpushed commits, stashes, and branches whose upstream is gone; dotfiles that aren't in the dotfiles repo; and packages and apps that the dotfiles repo doesn't list. Local-only work decides the exit code.
- **Behind**: what this machine hasn't caught up with: repos behind their remote, dotfiles in the repo but not linked, Brewfile packages not installed or outdated. Shown, but doesn't change the exit code.

Visibility first. No features that don't serve that question.

drift is built around subcommands, one per kind of check:

- `drift repos` compares git repos with their remotes.
- `drift dotfiles` compares the dotfiles repo's `home/` folder with `~`.
- `drift software` compares the dotfiles repo's `Brewfile` with installed brew packages, lists apps that nothing accounts for, and lists Brewfile packages with a newer version.

`dotfiles` and `software` replace the `dotfiles status` script in the dotfiles repo, minus its backups section and `--save`.

One command acts on what a check found: `drift dotfiles adopt <path>...` moves files from `~` into the dotfiles repo and links them back, replacing the dotfiles repo's `bin/adopt` script. It's the only part of drift that changes your files.

## Decisions so far

| Topic | Decision |
|---|---|
| Language | Rust |
| Name | `drift` |
| Repo | its own public repo; personal use only |
| Install | Homebrew tap `tstapleton/tap`; the formula builds from the release's source tarball |
| Releases | every push to `main` that passes CI releases, always as a patch bump, new features included. CI would release a hand-edited untagged version as is, but we don't edit it |
| Git access | shell out to the `git` CLI |
| Command shape | subcommands: `repos`, `dotfiles`, `software`; actions sit under the check they fix (`drift dotfiles adopt`) |
| Changing things | only `drift dotfiles adopt`, which moves files into the dotfiles repo and links them back, after asking. It runs no git commands; committing is up to you |
| Bare `drift` | runs every check |
| Dotfiles repo | a working tree with `home/` and `Brewfile`; `~/code/tstapleton/dotfiles` by default |
| Ignore lists | `home.ignore` and `apps.ignore` next to the config file (`~/.config/drift/`), not in the dotfiles repo. Plain names, like git's `~/.config/git/ignore`; the dotted `.gitignore` style is for files in a project root. The dotfiles repo can track them under `home/.config/drift/` like any other config |
| Local-only for dotfiles and software | "not tracked" (on this machine, not in the repo) counts. "Not applied" (in the repo, not on this machine) is shown but doesn't, like `behind` for repos |
| Snapshots (`dotfiles status --save`) | dropped; `drift --json` gives the same lists |
| Backup files (`.bak`) | no separate group; they're listed like any other untracked dotfile |
| Branch with no upstream | count commits ahead of `origin/<default branch>` |
| Clean worktrees | always shown |
| Bare repo layout | worktrunk's: the bare repo is `owner/repo/.git`; worktrees, including the default branch's, live in `owner/repo/<branch>`. A bare repo directly at `owner/repo` also works |
| Fetching | always fetch; deal with speed if it becomes a problem |
| Outdated software | `drift software` runs `brew update` every time, lists what `brew outdated` lists from the Brewfile, and links GitHub releases pages. No release counts, so no `gh` |
| Untracked files | list file names |
| Ignored files | never shown (config option is in Later) |
| Comparing two machines | non-goal |

## Goals (`drift repos`)

- Run from any directory. The config names the root(s) to scan.
- Config lives in `$XDG_CONFIG_HOME/drift/config.toml`, falling back to `~/.config/drift/config.toml`.
- Filter output to an owner, a repo, or `owner/repo`.
- Work with normal clones and with bare repos that hold worktrees, mixed in the same root.
- Fetch every repo on every run, so remote state is current.
- Report status per worktree:
  - up to date
  - uncommitted changes (staged or unstaged)
  - untracked files, with file names
  - needs push (local commits not on upstream)
  - needs pull (upstream commits not local)
  - no upstream configured (never pushed)
  - upstream deleted (tracking branch gone on the remote)
- List the unpushed commits per worktree.
- Show the date of the last commit per worktree, as relative time (`2d ago`).
- Show stash count per repo (stashes belong to the repo, not a worktree).
- Mark the default branch.
- Show every worktree, clean ones included.
- Use color, and turn it off when output is not a TTY or `NO_COLOR` is set.
- Fast, strict, well tested.

## Goals (`drift dotfiles`)

- List dotfiles under `~` that aren't in the dotfiles repo and that `home.ignore` doesn't list (not tracked).
- List files in `home/` whose link under `~` is missing or points elsewhere (not applied).
- Treat a real file where the repo's link should be as not tracked: its content may differ from the repo's.
- Adopt files into the repo with `drift dotfiles adopt`, and print the command that adopts what's not tracked.

## Goals (`drift software`)

- List formulae installed on request and casks installed that the Brewfile doesn't list (not tracked), with the `brew bundle add` commands that would add them.
- List `.app` bundles that no Brewfile cask or Brewfile `mas` entry covers and that `apps.ignore` doesn't list (not tracked). Apple's apps are skipped; App Store apps are marked.
- List Brewfile formulae and casks that aren't installed (not applied).
- List Brewfile formulae and casks with a newer version (outdated), with whether it's a major, minor, or patch change and a link to their release notes.

## Non-goals

- Running commands that change state. drift reads; it never commits, pushes, pulls, rebases, or deletes. The one git exception is `git fetch`, which updates remote-tracking refs (see Fetching). The one brew exception is `brew update`, which refreshes brew's package index and installs nothing (see Software). The one file exception is `drift dotfiles adopt` (see Adopt). It never applies links from the repo, installs, upgrades, or uninstalls: the dotfiles repo's `install.sh`, `brew bundle`, and `brew upgrade` do that.
- Acting as a general multi-repo command runner (mani, gita, and myrepos already do that).
- Being a git UI or a diff viewer.
- Comparing two machines. drift compares this machine with the remotes and the dotfiles repo, nothing else.
- Ignored files. Anything git ignores stays out of the output (see Later for a config option).

## Later

Ideas we may want, not part of the first version:

- **PR status** per worktree branch (open, merged, closed, none), to tell when a worktree is safe to delete. Likely through `gh`.
- **Ignored files**: a config option to show ignored files, plus drift-specific ignore rules, so `dist/` stays hidden but `.env` shows up.
- **Skip recent fetches**: skip the fetch for a repo when its last fetch was recent (for example under 10 minutes), if always fetching gets slow.
- **Many clean worktrees**: better handling when a repo has lots of clean worktrees, such as collapsing them into one line or a `--dirty` flag.
- **Branches without a worktree**: show local branches that are not checked out anywhere but have commits that aren't on the remote.
- **Shell completions**: `drift completions <shell>`, generated by `clap_complete`.
- **Prebuilt binaries**: `dist` for release binaries, only if building from source becomes a problem.
- **App Store apps not installed**: Brewfile `mas` entries that aren't installed, as not applied. `dotfiles status` didn't check these either.
- **macOS settings**: a `drift macos` check. Not applied: settings in the dotfiles repo's `macos/defaults.sh` whose current value differs (simple `defaults write` lines only, or `defaults.sh` as data). Not tracked: settings changed by hand but never scripted, which needs a fresh-user baseline per macOS version and filtering for noise. Wait until a lost setting shows it's worth it.

## Prior art

Tools reviewed before deciding to build drift (last commit dates as of 2026-11-25):

- **fresh**, Rands's private script that walks `~/Projects` for uncommitted changes, unpushed commits, and stale repos. The starting idea. Source not published. https://randsinrepose.com/archives/better-faster-and-even-more/
- **gitpane** (2026-11-24), multi-repo TUI with per-worktree rows. https://github.com/affromero/gitpane
- **gwq** (2026-10-03), worktree manager with a global status dashboard. https://github.com/d-kuro/gwq
- **repo-health** (2026-11-05), closest in purpose to drift; needs mani and a systemd timer. https://github.com/gorschu/repo-health
- **worktrunk** (2026-11-25), worktree manager; `wt list` is per repo. https://github.com/max-sixty/worktrunk
- **mgitstatus** (2026-09-12), plain list of uncommitted, untracked, unpushed. https://github.com/fboender/multi-git-status

Why build: most tools find repos by looking for a `.git` directory, which misses bare repos and either skips or double counts worktrees. The worktree-aware ones are TUIs or worktree managers, not a fast, scriptable "what only exists on this machine" report.

## Terms

- **Root**: a directory from the config that contains repos.
- **Owner**: the first path segment under the root.
- **Repo**: one git repository at `<root>/<owner>/<repo>`. Either a normal clone or a bare repo.
- **Worktree**: a checked-out working directory. A normal clone has one worktree. A bare repo holds its worktrees as subdirectories, including one for the default branch.
- **Dotfiles repo**: the working tree of the repo that holds `home/` (mirrors `~`, linked file by file) and `Brewfile`.
- **Ignore file**: `home.ignore` or `apps.ignore` in the config file's folder. One glob per line; `#` starts a comment, including after a glob. `*` and `?` stay within one path segment; `**` crosses segments. A missing file ignores nothing.
- **Not tracked**: on this machine, not in the dotfiles repo. Local-only.
- **Not applied**: in the dotfiles repo, not on this machine. Not local-only; the dotfiles repo's `install.sh` fixes it.

## Discovery

Layout is `<root>/<owner>/<repo>`. drift looks exactly two levels below each root and goes no deeper.

For each `<owner>/<repo>` directory, drift asks git rather than guessing from the files, with one call: `git rev-parse --is-bare-repository --path-format=absolute --git-dir --git-common-dir`.

1. git says it is not a repository, or the repository it found is not this directory or its `.git` (for example a parent directory is a repo): skip it.
2. The git dir and the common dir differ: it is a linked worktree of some other repo (such as worktrunk's `repo.branch` sibling directories for normal clones): skip it. It shows up under the repo it belongs to.
3. It is bare: it is a bare repo.
4. Otherwise it is a normal clone.

Bare repo layout, as set up by [worktrunk](https://worktrunk.dev/tips-patterns/#bare-repository-layout):

```
~/code/tstapleton/dotfiles/.git/   bare repo (git clone --bare <url> dotfiles/.git)
~/code/tstapleton/dotfiles/main/   worktree for the default branch
~/code/tstapleton/dotfiles/zed/    another worktree
```

A bare repo directly at `~/code/tstapleton/dotfiles/` (HEAD, objects/, refs/ in that directory) is found the same way.

Worktrees come from `git worktree list --porcelain -z`, not from walking directories. drift never treats a worktree directory as a repo of its own.

The default branch is the first of:

1. what `origin/HEAD` points to (set by `git clone`, by worktrunk's `git remote set-head origin --auto`, and by `git fetch` since git 2.48)
2. for a bare repo, what its own `HEAD` points to
3. `main`, then `master`, if it exists on `origin`
4. otherwise unknown, and no worktree gets the `*`

Worktrees whose directory is gone (prunable) are reported, not hidden.

## Fetching

needs-pull and upstream-deleted are only accurate after a fetch, so drift always fetches.

- Fetch all repos in parallel on start, with `--prune`, so deleted upstream branches show up.
- Fetch only touches remote-tracking refs: `git fetch --prune --no-prune-tags --no-write-fetch-head --no-auto-maintenance`. `--no-prune-tags` overrides a `fetch.pruneTags` setting, which would otherwise delete local-only tags.
- Fetch failures (offline, auth) do not stop the run. The repo is marked "fetch failed" with a one-line reason from git, and the rest of its status is still shown, based on the refs already on disk.
- Fetch never prompts for credentials (`GIT_TERMINAL_PROMPT=0`, empty `GIT_ASKPASS`, ssh `BatchMode=yes`) and gives up on an unreachable ssh host after 10 seconds (ssh `ConnectTimeout=10`).
- Performance is a later problem (see Later).

## Dotfiles

Each file in `<repo>/home/` (except `.DS_Store`) should be a symlink at the same path under `~`, pointing at that file. For each one:

| Under `~` | Result |
|---|---|
| a symlink to the repo's file (compared as written, or after resolving both) | fine |
| nothing | not applied: missing link |
| a symlink somewhere else | not applied: wrong link, with its target |
| a real file or folder | not tracked: in the way of the link |

Then drift walks `~` for what the repo doesn't have:

- At the top of `~`, only names starting with `.` count.
- A path that matches a glob in `home.ignore` is skipped. Globs are relative to `~`.
- drift goes into a folder only when `home/` has the same folder, so `~/.config` is listed by what's inside it. Any other folder is listed whole (`~/.aws/`), and only if something inside it isn't ignored, like git.
- A path whose file is in `home/` is covered by the link check above.
- A symlink that points to a file in the dotfiles repo is tracked. Any other symlink is listed.
- Only files are linked, never folders. A symlink to a folder in the dotfiles repo is an error (exit 2) that names it, so it can be replaced with links to each file.
- A folder drift can't read is an error, not a silent skip, so nothing local-only is missed. Give the terminal Full Disk Access if that happens under `~`.

## Adopt

`drift dotfiles adopt <path>...` moves each file to the same place under `<repo>/home/` and links it back, so `~/.config/ghostty/config` becomes `<repo>/home/.config/ghostty/config`.

- A relative path is taken from the current folder.
- Only files are adopted. A folder is skipped, so each file is named on its own and looked at first; a shell glob (`~/.config/zed/*`) names the files in one.
- Skipped with a `skip:` line on stderr: a folder, a path that doesn't exist, isn't inside `~`, is inside the dotfiles repo (named directly or reached through a link), matches `home.ignore` (or sits in a folder that does), already exists in the repo, or is a symlink pointing outside the repo.
- Left alone without a message: symlinks into the repo (already adopted).
- It prints what it will move and asks `[y/N]` on stdin before changing anything. Anything but `y` or `yes` cancels.
- It creates folders under `<repo>/home/` as needed, then moves each file and links it back. If one fails, it stops; files already moved stay adopted.
- It runs no git commands.
- Exit code: 0 when everything named was adopted (or already was), 1 when something was skipped or the answer was no, 2 on error. `--json` is an error.

`drift dotfiles` ends its "not tracked" list with the adopt command for the untracked files in it, and leaves the line out when there are none. It leaves out folders, which are listed whole and are often app state or secrets (`~/.aws/`), so look inside one and adopt or ignore what's there. It also leaves out files in the way of a link, which the repo already has. Paths that need it are quoted after the `~/`.

## Software

From brew, run at the same time with `HOMEBREW_NO_AUTO_UPDATE=1`:

- `brew bundle list --formula --file <Brewfile>` and `--cask`: what the Brewfile lists.
- `brew list --formula` and `brew list --cask`: what's installed.
- `brew leaves --installed-on-request`: formulae installed on purpose, not as dependencies.
- `brew info --cask --json=v2 <casks>`: the `.app` bundles that Brewfile casks and installed casks install.

Formulae and casks compare by short name, so `oven-sh/bun/bun` and `bun` match.

| List | What's in it |
|---|---|
| not tracked | leaves not in the Brewfile; installed casks not in the Brewfile; apps nothing covers |
| not applied | Brewfile formulae and casks that aren't installed |
| outdated | Brewfile formulae and casks that `brew outdated` lists |

Apps are the `.app` bundles directly in each `app_dirs` folder (`/Applications` and `~/Applications` by default). An app is covered, in this order, when:

1. a Brewfile cask installs it (by `.app` name), or an installed cask that's already listed as not tracked does
2. a glob in `apps.ignore` matches its `.app` name, such as an app installed by hand. A comment after the glob can say where to get it:
   ```
   Festivitas.app    # https://festivitas.app/
   ```
3. its bundle ID (`plutil`) starts with `com.apple.`: it came with macOS
4. it has an App Store receipt and its App Store ID (Spotlight's `kMDItemAppStoreAdamID`, through `mdls`) matches a Brewfile `mas ... id:`
5. its name matches a Brewfile `mas` name loosely (lowercase letters and digits only, so `Things 3` matches `Things3.app`), for apps Spotlight has no ID for

An uncovered app with an App Store receipt is marked "App Store".

Brew missing, a brew command failing, or a missing Brewfile is an error. A missing `apps.ignore` or app folder is empty.

### Outdated

1. `brew update` first, so brew's package index is current. A failure (offline) doesn't stop the check: drift adds a one-line warning with brew's reason and uses the index already on disk.
2. `brew outdated --json=v2`: installed and latest versions. Without `--greedy`, so the list is exactly what `brew upgrade` upgrades. brew reads the real version of casks that update themselves, so those only show when they really are behind. Only Brewfile entries count, by short name. brew's revision suffix (`3.26.0_1`) and a cask's build (`4.99.0,245822`) are dropped.
3. `brew info --json=v2 --formula <names>` and `--cask <names>`: where each one downloads from. A formula's `urls.stable.url`, a cask's `url`.
4. When that URL is on `github.com`, the package links to `https://github.com/<owner>/<repo>/releases`. Packages that aren't on GitHub show no link, never a homepage.

## Status per worktree

Gathered from one `git status --porcelain=v2 --branch -z` call per worktree, plus:

- `git log -1 --format=%ct` for last commit time
- `git log @{upstream}..HEAD` for unpushed commits
- for a branch with no upstream, unpushed commits are counted against `origin/<default branch>`

States, in priority order for color:

| State | Meaning |
|---|---|
| conflict | merge or rebase in progress, or unmerged paths |
| uncommitted | staged or unstaged changes to tracked files |
| untracked | untracked files that are not ignored |
| unpushed | ahead of upstream, or ahead of the default branch when there is no upstream |
| behind | behind upstream |
| upstream gone | branch had an upstream that no longer exists |
| no upstream | branch was never pushed |
| detached | HEAD is detached |
| clean | none of the above |

A worktree can have more than one state. All of them show; the first one sets the color.

## Output

Tree view, grouped by owner, so the owner isn't repeated on every line:

```
tstapleton
  dotfiles                         stash 1
    main *                         clean                      2d ago
    zed                            uncommitted, untracked     4h ago
      ? notes/scratch.md
      ? tmp.log
    old-brew-cleanup               unpushed 2, upstream gone  3w ago
      a1b2c3d drop mas entries
      d4e5f6a move Brewfile
  notes                            fetch failed (offline)
    main *                         unpushed 1                 1h ago
      9f8e7d6 add todo
```

- States are listed in priority order, so the first one names the color.
- `*` marks the default branch.
- Clean worktrees are shown.
- With no repos, it prints `no repos`.
- Untracked files and unpushed commits are listed under the worktree, capped (for example 5, then "+12 more").

`drift dotfiles` and `drift software` print a "not tracked" list and a "not applied" list, each left out when empty, or `clean` when both are:

```
not tracked
  ~/.aws/
  ~/.gitconfig  file in the way of the repo's link
  to add: drift dotfiles adopt ~/.aws
not applied
  ~/.vimrc      missing link
  ~/.zshrc      links to ~/old/.zshrc
```

```
not tracked
  brew "llm"
  cask "slack"
  Loose.app
  Things3.app     App Store
  to add: brew bundle add llm
  to add: brew bundle add --cask slack
not applied
  brew "jq"
outdated
  brew "bat"      minor  0.26.1 → 0.27.0
    https://github.com/sharkdp/bat/releases
  brew "git"      minor  2.55.0 → 2.56.1
  cask "codex"    major  0.172.0 → 1.0.0
    https://github.com/openai/codex/releases
  cask "firefox"  patch  161.0 → 161.0.1
  to update: brew upgrade
brew update failed: <reason>; outdated uses brew's cached data
```

`drift software` adds an "outdated" list after "not applied", and `clean` means all three are empty. Notes line up across all lists. Each outdated package says which part of the version changed: the first dotted part is `major`, the second `minor`, any later one `patch` (a part only one side has counts as 0). Nothing is shown when that part isn't a number, such as a date version. For `0.x` versions, `minor` follows the position, not semver's meaning. The releases page goes on a dim line under the package, indented like files under a worktree. The `brew update` warning, when there is one, is the last line, after `clean` too.

Not tracked is yellow, not applied and outdated cyan, `clean` green, the `brew update` warning red. In the outdated list, the bump and versions are bold for major, plain for minor, and dim for patch; the releases page and the `to update` hint are dim.

Bare `drift` prints each check under a `[repos]`, `[dotfiles]`, `[software]` header, separated by a blank line.

Other formats:

- `--json` for scripting, with a stable schema. Lists are not capped, `fetch_error` keeps git's full message, and each repo and worktree has a `local_only` flag.
- Exit code: 0 when nothing is local-only, 1 when any local-only work exists, 2 on error. Lets drift run as a check before switching machines.
- Local-only work is what only exists on this machine: a worktree that is in conflict, uncommitted, untracked, unpushed, or whose upstream is gone; a worktree whose directory is gone; a stash; or anything in a "not tracked" list. Behind, no upstream (with nothing unpushed), detached (with nothing unpushed), clean, "not applied", and "outdated" are not. A failed fetch does not change the exit code; status is still read from the refs on disk.

## CLI

```
drift repos                        # everything
drift repos tstapleton             # one owner
drift repos tstapleton/dotfiles    # one repo
drift repos dotfiles               # repo name, any owner
drift repos tstapleton notes       # several filters: repos matching any
drift repos --json
drift dotfiles                     # dotfiles repo's home/ vs ~
drift dotfiles adopt ~/.npmrc      # move into the repo and link back
drift software                     # Brewfile vs what's installed, unknown apps, outdated packages
drift                              # every check
drift --help
drift --version
```

Filters match exactly. A filter that matches no repo is an error (exit 2), so a typo can't pass as "nothing local-only." Only matching repos are fetched.

Rules that apply to every subcommand, so later ones fit without changes:

- Global flags: `--json`, `--color <auto|always|never>`, `--config <path>`.
- One exit code contract for checks: 0 nothing local-only, 1 local-only work found, 2 error. Actions define their own 0 and 1; 2 is always an error.
- One config file, with a table per subcommand.
- One JSON envelope: `{ "version": 1, "command": "repos", "data": ... }`, so scripts can tell which check produced it and the schema can change safely.
- Subcommands are nouns for what is being checked (`repos`), not verbs. An action is a verb under the check it fixes (`dotfiles adopt`); with no action, the noun runs its check.

Bare `drift` runs every check at the same time and prints them in a fixed order. Its exit code is the highest of the checks' exit codes. With `--json`, it prints one envelope per check in an array. A check that fails prints its error to stderr; the others still print, and the exit code is 2.

JSON data for `dotfiles`: `repo`, `home`, `local_only`, `not_tracked` (`path`, `kind`: `file`, `dir`, or `in_the_way`), and `not_applied` (`path`, `state`: `missing` or `wrong_link`, `target`). Paths are absolute. For `software`: `brewfile`, `local_only`, `not_tracked` (`formulae`, `casks`, `apps` with `name`, `path`, `app_store`), `not_applied` (`formulae`, `casks`), `outdated` (`formulae`, `casks`, each with `name`, `installed`, `latest`, `bump`: `major`, `minor`, `patch`, or `null`, and `url`: the releases page or `null`), and `update_error` (brew's reason, or `null`).

## Config

```toml
concurrency = 8

[repos]
roots = ["~/code"]

# optional
exclude = ["someowner/archived-repo"]
max_listed = 5

[dotfiles]
repo = "~/code/tstapleton/dotfiles"

[software]
brewfile = "~/code/tstapleton/dotfiles/Brewfile"
app_dirs = ["/Applications", "~/Applications"]
```

Unknown keys are an error (`#[serde(deny_unknown_fields)]`), so typos don't pass silently.

- Every key is optional; the values above are the defaults. With no config file at the default location, drift runs with the defaults, so it works right after install.
- `--config <path>` uses that file instead, and the file must exist.
- A relative `XDG_CONFIG_HOME` is ignored, as the XDG spec says.
- `roots` entries must be absolute or start with `~/`; a leading `~` is the only expansion. `roots` can't be empty.
- `exclude` takes the same forms as filters (owner, repo name, `owner/repo`). Excluded repos are skipped before filters and fetching, so a filter can't select them.
- `concurrency` must be at least 1. It's how many repos the `repos` check works on at once (discovery, fetch, and status), and how many apps the `software` check looks up at once. As a top-level key it goes before the first table.
- `repo`, `brewfile`, and `app_dirs` entries follow the same path rules as `roots`.
- The ignore files, `home.ignore` and `apps.ignore`, are read from the folder that holds the config file (also with `--config`), whether or not the config file exists.

## Performance

- Repos are independent: scan and fetch in parallel with a bounded pool.
- Target for the local scan (no fetch): under 1s for 100 repos on a warm disk.
- No per-file work in drift itself; git does the walking.

## Git access

Decided: shell out to the `git` CLI. The options considered:

| | `git` CLI | gix (gitoxide) | git2 (libgit2) |
|---|---|---|---|
| What it is | run `git` as a child process, parse its output | pure Rust git library | Rust bindings to the C library libgit2 |
| Fetch and auth | same as your terminal: ssh agent, credential helpers, `includeIf`, `insteadOf` | has its own fetch and transport; needs checking against your setup | auth through callbacks drift has to write; ssh agent needs wiring |
| Matches what `git status` says | yes, by definition | close; reimplementation, edge cases may differ | close; reimplementation, edge cases may differ |
| Worktrees | full support | supported, less battle tested | limited |
| Speed | a process per command (a few ms each); fine with parallelism at ~100 repos | fastest; no processes | fast |
| Parsing | text parsing; porcelain formats are stable and meant for scripts | typed API, no parsing | typed API, no parsing |
| Dependencies | needs `git` installed (always true on your machines) | large crate tree, longer compile times, 0.x versions with API changes | C dependency, build complexity |
| Testing | tests use the same git that users run | must also verify it agrees with git | must also verify it agrees with git |

Why the `git` CLI: the question drift answers is "what would git say," and the cheapest way to be correct is to ask git. All git calls go through one module (a Rust trait) so a library can replace hot paths later if speed demands it.

## Strictness

Rust's compiler already covers much of what TS `strict` adds: no null (`Option` instead), errors are values (`Result`) that must be handled, `match` must cover every case, and unused `Result`s warn. On top of that:

`Cargo.toml`:

```toml
[lints.rust]
unsafe_code = "forbid"
missing_debug_implementations = "warn"
unreachable_pub = "warn"
unused_qualifications = "warn"

[lints.clippy]
pedantic = { level = "warn", priority = -1 }
# crash and leftover-code lints from the restriction group
unwrap_used = "warn"
expect_used = "warn"
panic = "warn"
todo = "warn"
unimplemented = "warn"
dbg_macro = "warn"
allow_attributes_without_reason = "warn"
indexing_slicing = "warn"
string_slice = "warn"
```

- `pedantic` is clippy's strict group, closest to a strict eslint preset. Individual lints can be turned off with a stated reason.
- `unwrap_used` / `expect_used` / `panic` mean the program can't crash on bad input; every failure goes through `Result` to exit code 2 with a message.
- `indexing_slicing` / `string_slice` close the other common crash: `items[i]` or `&text[a..b]` out of range (or inside a UTF-8 character). Use `.get(..)` instead.
- `allow_attributes_without_reason` forces a written reason on every lint exception, like requiring a comment on `eslint-disable`.
- `clippy.toml` sets `allow-unwrap-in-tests`, `allow-expect-in-tests`, and `allow-indexing-slicing-in-tests` to `true`.
- CI turns every warning into a failure: `cargo clippy --all-targets -- -D warnings`.
- `rust-version` in `Cargo.toml` pins the minimum Rust version.
- Release profile keeps `overflow-checks = true`, so integer overflow fails loudly instead of wrapping.
- Config parsing denies unknown fields.
- Unknown git output is an error, not a guess.

## Testing

- Use git porcelain formats (`--porcelain=v2`, `-z`) so paths with spaces or unicode parse correctly.
- Unit tests sit next to the code they test, for parsers (status, worktree list), state classification, relative time, and filtering.
- Integration tests build real repos in temp directories: normal clone, bare repo with worktrees, detached HEAD, deleted upstream, never-pushed branch, stash, conflict, unicode paths, prunable worktree, and a local bare "remote" so push and pull states can be produced without a network.
- Snapshot tests (`insta`) for the tree and JSON output.
- Relative time takes an injected clock so tests are stable.
- The `dotfiles` check and `adopt` are tested against temp folders standing in for the repo and `~`.
- The `software` check runs `brew`, `plutil`, and `mdls` through a trait; unit tests answer from a table, and CLI tests put a fake `brew` script first on `PATH`. Tests never read the real `/Applications` or brew.

## Development tooling

| Job | Tool | JS equivalent |
|---|---|---|
| Toolchain version | `rustup` + `rust-toolchain.toml` | `.nvmrc` / volta |
| Package manager, scripts | `cargo` | npm / pnpm |
| Typecheck | `cargo check` (the compiler) | `tsc --noEmit` |
| Lint | `cargo clippy` with `-D warnings` | eslint |
| Format | `cargo fmt` (rustfmt) | prettier |
| Unit tests | `#[test]` in the same file, run with `cargo nextest` | vitest |
| Integration tests | `tests/` folder + `assert_cmd` | vitest calling the built CLI |
| Snapshot tests | `insta` + `cargo insta review` | vitest snapshots |
| Watch mode | `bacon` (cargo-watch is no longer maintained) | `vitest --watch` / nodemon |
| Dependency audit | `cargo deny` | `npm audit` + license checker |
| Install | Homebrew tap, formula builds from source | `npm install -g` from the registry |

Likely crates: `clap` (CLI args and subcommands), `serde` + `toml` (config), `serde_json` (`--json` and `brew info` output), `globset` (ignore file globs), `anyhow` / `thiserror` (errors), `anstream` / `owo-colors` (color), `rayon` or `std::thread` (parallelism), `tempfile` (test fixtures).

CI runs `fmt --check`, `clippy --all-targets -D warnings`, `nextest`, and `deny`.

## Install

drift installs from a Homebrew tap, `tstapleton/homebrew-tap`, so `brew upgrade` keeps it current like every other tool. The formula builds from the release's source tarball with `depends_on "rust" => :build`; there are no prebuilt binaries.

- New machine: the dotfiles Brewfile has `tap "tstapleton/tap"` and `brew "drift"`.
- Updating: `brew upgrade drift`.
- Local development: `cargo install --path .` puts `drift` in `~/.cargo/bin`. rustup and `rust-toolchain.toml` stay the toolchain for developing drift.

## Releasing

Every push to `main` is a release. The `release` job in `ci.yml` runs after the checks pass:

1. Read the version from `Cargo.toml`. If `v<version>` is already tagged, bump the patch number, update `Cargo.toml` and `Cargo.lock`, and commit `Release v<version>`. If it isn't tagged (a minor or major bump edited by hand), release it as is.
2. Tag `v<version>`, push the commit and tag to `main` together, and create a GitHub release with generated notes.
3. Point the tap's `Formula/drift.rb` at the tag's source tarball and its `sha256`, and push that to the tap.

Releases are always patch bumps, even for new features or JSON changes: nobody else uses drift, so the version number only needs to grow. Don't edit the version in `Cargo.toml` by hand.

The bump commit is pushed with the workflow's own token, which doesn't trigger another run. Pushing to the tap uses the `HOMEBREW_TAP_TOKEN` secret, a fine-grained token with contents write on the tap repo only.

## Open questions

None right now.

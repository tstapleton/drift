# drift

Shows what exists on this machine but nowhere else: local git work across every repo and worktree under `~/code`, dotfiles that aren't in the dotfiles repo, and packages and apps that its Brewfile doesn't list.

Run it before switching machines, deleting a worktree, or wiping a laptop. It has three checks:

- `drift repos` lists uncommitted edits, untracked files, unpushed commits, stashes, and branches whose upstream is gone. It works with normal clones and with bare repos that hold worktrees ([worktrunk's layout](https://worktrunk.dev/tips-patterns/#bare-repository-layout)), mixed in the same directory.
- `drift dotfiles` compares the dotfiles repo's `home/` folder with `~`. `drift dotfiles adopt` moves files into the repo and links them back.
- `drift software` compares the dotfiles repo's `Brewfile` with installed brew packages, and lists apps that nothing accounts for.

```
tstapleton
  dotfiles            stash 1
    main *            clean                      2d ago
    zed               uncommitted, untracked     4h ago
      ? notes/scratch.md
      ? tmp.log
    old-brew-cleanup  unpushed 2, upstream gone  3w ago
      a1b2c3d drop mas entries
      d4e5f6a move Brewfile
  notes               fetch failed (offline)
    main *            unpushed 1                 1h ago
      9f8e7d6 add todo
```

`*` marks the default branch. A worktree can have several states; the first one sets its color.

drift only reads, with two exceptions. `git fetch --prune` runs on every repo so remote state is current; it only updates remote-tracking refs: local tags are kept, and no `FETCH_HEAD` or background maintenance is written. `drift dotfiles adopt` moves the files you name into the dotfiles repo, after asking. drift never applies the repo's links or installs anything; that's the dotfiles repo's `install.sh` and `brew bundle`.

## Install

```sh
brew install tstapleton/tap/drift
```

Or in a Brewfile:

```ruby
tap "tstapleton/tap"
brew "drift"
```

The formula builds drift from source; Homebrew installs Rust for the build. `brew upgrade drift` picks up new releases.

## Usage

```sh
drift                              # every check
drift repos                        # every repo
drift repos tstapleton             # one owner
drift repos dotfiles               # a repo name, any owner
drift repos tstapleton/dotfiles    # one repo
drift repos --json                 # for scripts
drift dotfiles                     # dotfiles repo's home/ vs ~
drift dotfiles adopt ~/.npmrc      # move into the repo and link back
drift software                     # Brewfile vs what's installed, plus unknown apps
```

Bare `drift` runs all three at once and prints each under a `[repos]`, `[dotfiles]`, `[software]` header. If one fails, the others still print and drift exits 2.

Filters match exactly. A filter that matches no repo is an error, so a typo can't pass as "nothing to worry about."

Flags that work with every command: `--json`, `--color auto|always|never`, `--config <path>`. Color is off when stdout isn't a terminal or `NO_COLOR` is set.

### Exit codes

| Code | Meaning |
|---|---|
| 0 | nothing exists only on this machine |
| 1 | local-only work found |
| 2 | error |

Local-only work is a worktree that is in conflict, uncommitted, untracked, unpushed, or whose upstream is gone; a worktree whose directory is gone; a stash; or anything `dotfiles` or `software` lists as "not tracked." Being behind the remote, having no upstream, a detached HEAD, or "not applied" don't count on their own. A failed fetch doesn't change the exit code; status then comes from the refs already on disk.

```sh
drift > /dev/null || echo "not safe to wipe yet"
```

### States

| State | Meaning |
|---|---|
| conflict | merge or rebase in progress, or unmerged paths |
| uncommitted | staged or unstaged changes to tracked files |
| untracked | untracked files that aren't ignored |
| unpushed | commits not on the upstream, or not on `origin/<default>` when there is no upstream |
| behind | upstream has commits this branch doesn't |
| upstream gone | the branch's upstream was deleted on the remote |
| no upstream | the branch was never pushed |
| detached | HEAD is detached |
| clean | none of the above |

### Dotfiles and software

Both print two lists, or `clean`:

- **Not tracked:** on this machine, not in the dotfiles repo. Local-only, so drift exits 1.
- **Not applied:** in the dotfiles repo, not on this machine. Shown, but doesn't affect the exit code. Run the dotfiles repo's `./install.sh` to fix.

```
not tracked
  ~/.aws/
  ~/.npmrc
  ~/.gitconfig  file in the way of the repo's link
  to add: drift dotfiles adopt ~/.npmrc
not applied
  ~/.vimrc      missing link
```

`drift dotfiles` expects each file in `<repo>/home/` to be symlinked at the same path under `~`. It walks `~` for dotfiles the repo doesn't have, skipping globs listed in `home.ignore` (see Config). It goes into a folder only when `home/` has the same folder, so `~/.config` is listed by what's inside it. A real file where a link should be counts as not tracked, since it may hold changes. Only files are linked: a symlink to a folder in the repo is an error.

### Adopt

Review a file first, then adopt it:

```sh
drift dotfiles adopt ~/.config/ghostty/config
```

`adopt` moves the file to the same place under `<repo>/home/` and links it back. It adopts files only: name each one (a shell glob like `~/.config/zed/*` works), and a folder is skipped. It shows what it will move and asks before it changes anything. It skips folders, paths inside the dotfiles repo, paths in `home.ignore`, files already in the repo, and symlinks that point outside the repo. It doesn't commit; that's up to you. Exit code 0 means everything was adopted, 1 means something was skipped or you said no.

```
not tracked
  brew "llm"
  Loose.app
  Things3.app  App Store
  to add: brew bundle add llm
not applied
  cask "zed"
```

`drift software` compares the Brewfile with `brew leaves --installed-on-request` and `brew list --cask`, both ways. It also lists `.app` bundles in `/Applications` and `~/Applications` that no Brewfile cask or Brewfile `mas` entry covers and that `apps.ignore` doesn't list. Apple's own apps are skipped. It needs `brew` on the `PATH`.

If drift can't read a folder under `~`, it stops with an error rather than skip it. Give the terminal Full Disk Access if that happens.

### JSON

`drift repos --json` prints one envelope; bare `drift --json` prints an array with one envelope per check.

```json
{
  "version": 1,
  "command": "repos",
  "data": [
    {
      "owner": "tstapleton",
      "name": "notes",
      "path": "/Users/you/code/tstapleton/notes",
      "kind": "clone",
      "default_branch": "main",
      "stash_count": 0,
      "fetch_error": null,
      "local_only": true,
      "worktrees": [
        {
          "path": "/Users/you/code/tstapleton/notes",
          "branch": "main",
          "is_default": true,
          "local_only": true,
          "status": {
            "states": ["unpushed"],
            "upstream": "origin/main",
            "behind": 0,
            "last_commit": 1764000000,
            "untracked": [],
            "unpushed": [{ "hash": "9f8e7d6…", "subject": "add todo" }]
          }
        }
      ]
    }
  ]
}
```

`status` is `null` when a worktree's directory is gone; `branch` is `null` when HEAD is detached. Lists aren't capped in JSON. `version` changes on any breaking schema change.

`drift dotfiles --json` and `drift software --json` have the same envelope, with `local_only`, `not_tracked`, and `not_applied` in `data`; `SPEC.md` has the fields. `drift --json > snapshot.json` keeps a full record to compare later.

## Config

Optional. drift reads `$XDG_CONFIG_HOME/drift/config.toml`, falling back to `~/.config/drift/config.toml`. Without a file it uses the defaults below.

```toml
concurrency = 8             # repos, or apps, worked on at once

[repos]
roots = ["~/code"]          # directories laid out as <root>/<owner>/<repo>
exclude = []                # owner, repo name, or owner/repo
max_listed = 5              # untracked files or commits shown before "+N more"

[dotfiles]
repo = "~/code/tstapleton/dotfiles"   # holds home/

[software]
brewfile = "~/code/tstapleton/dotfiles/Brewfile"
app_dirs = ["/Applications", "~/Applications"]
```

Two ignore files sit next to the config file, in `~/.config/drift/`. Both are optional; one glob per line, `#` starts a comment. `*` stays within a folder and `**` crosses folders.

- `home.ignore`: paths under `~` that `drift dotfiles` skips, such as caches and history. Relative to `~`.
- `apps.ignore`: `.app` names that `drift software` skips, such as apps installed by hand. A comment can say where to get each one, so the file doubles as the list of apps to update yourself:

```
# Installed by hand. Update these yourself.
Festivitas.app                 # https://festivitas.app/
Claude Code URL Handler.app    # downloaded by Claude
```

Unknown keys are errors, so typos don't pass silently. `--config <path>` uses another file, which must exist.

## Development

Rust, pinned in `rust-toolchain.toml`. `SPEC.md` is the source of truth for what drift does and why.

Tools: `brew install rustup cargo-nextest cargo-deny`.

To try a local build, `cargo install --path .` puts `drift` in `~/.cargo/bin`, which needs to come before Homebrew's `bin` on your `PATH`.

Before calling anything done, run the same four checks CI runs:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo nextest run
cargo deny check
```

### Pushing and releasing

Every push to `main` that passes CI is released. The `release` job in `.github/workflows/ci.yml` bumps the patch version in `Cargo.toml` and `Cargo.lock`, commits `Release vX.Y.Z` to `main`, tags it, creates a GitHub release, and updates the formula in [`tstapleton/homebrew-tap`](https://github.com/tstapleton/homebrew-tap).

That bump commit means your local `main` is one commit behind after every push. Pull before the next push:

```sh
git pull --rebase
```

(`git config pull.rebase true` makes plain `git pull` do this.) Otherwise the push is rejected, or a merge commit ends up on `main`.

For a minor or major release, set the version in `Cargo.toml` yourself (say `0.2.0`), run `cargo check` to update `Cargo.lock`, and push. A version that isn't tagged yet is released as is, without a bump.

The job needs the `HOMEBREW_TAP_TOKEN` secret: a fine-grained token with contents write access to the tap repo only.

Tests build real git repos in temp directories, including a local bare repo as the remote. `dotfiles` tests use temp folders for the repo and `~`; `software` tests answer brew from a table or a fake `brew` script, never the real machine. Output is covered by [insta](https://insta.rs) snapshots in `src/snapshots/`; review changes with `cargo insta review` (`cargo install cargo-insta`) or by diffing the `.snap.new` files.

| Path | What's there |
|---|---|
| `src/git.rs` | the only place drift runs git, plus parsers for its output |
| `src/discovery.rs` | finds repos, worktrees, and default branches |
| `src/status.rs` | per-worktree status and state classification |
| `src/repos.rs` | the `repos` check: discover, filter, fetch, status |
| `src/dotfiles.rs` | the `dotfiles` check: links and untracked dotfiles |
| `src/adopt.rs` | `dotfiles adopt`: plans, then moves files into the repo and links them back |
| `src/fs.rs` | file helpers shared by `dotfiles` and `adopt` |
| `src/software.rs` | the `software` check: brew and apps, plus the runner for `brew`, `plutil`, `mdls` |
| `src/lines.rs` | reads ignore files and other line-based lists |
| `src/pool.rs` | bounded worker pool |
| `src/output.rs` | tree view for `repos` |
| `src/list_output.rs` | text output for `dotfiles` and `software` |
| `src/json.rs` | `--json` schema |
| `src/config.rs` | config file |
| `src/main.rs` | CLI flags, exit codes, printing |
| `tests/` | integration tests; `tests/common` builds fixture repos |

## License

MIT

# drift

Shows what exists on this machine but not on the remote, across every git repo and worktree under `~/code`.

Run it before switching machines, deleting a worktree, or wiping a laptop. It lists uncommitted edits, untracked files, unpushed commits, stashes, and branches whose upstream is gone. It works with normal clones and with bare repos that hold worktrees ([worktrunk's layout](https://worktrunk.dev/tips-patterns/#bare-repository-layout)), mixed in the same directory.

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

drift only reads. The one exception is `git fetch --prune`, which runs on every repo so remote state is current. It only updates remote-tracking refs: local tags are kept, and no `FETCH_HEAD` or background maintenance is written.

## Install

```sh
cargo install --git https://github.com/tstapleton/drift
```

Or from a checkout: `cargo install --path .`. Both put `drift` in `~/.cargo/bin`, which needs to be on your `PATH`.

With Homebrew Bundle, add this to a Brewfile:

```ruby
brew "rustup"
cargo "drift", source: "https://github.com/tstapleton/drift"
```

## Usage

```sh
drift                              # every check (only repos for now)
drift repos                        # every repo
drift repos tstapleton             # one owner
drift repos dotfiles               # a repo name, any owner
drift repos tstapleton/dotfiles    # one repo
drift repos --json                 # for scripts
```

Filters match exactly. A filter that matches no repo is an error, so a typo can't pass as "nothing to worry about."

Flags that work with every command: `--json`, `--color auto|always|never`, `--config <path>`. Color is off when stdout isn't a terminal or `NO_COLOR` is set.

### Exit codes

| Code | Meaning |
|---|---|
| 0 | nothing exists only on this machine |
| 1 | local-only work found |
| 2 | error |

Local-only work is a worktree that is in conflict, uncommitted, untracked, unpushed, or whose upstream is gone; a worktree whose directory is gone; or a stash. Being behind the remote, having no upstream, or a detached HEAD don't count on their own. A failed fetch doesn't change the exit code; status then comes from the refs already on disk.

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

## Config

Optional. drift reads `$XDG_CONFIG_HOME/drift/config.toml`, falling back to `~/.config/drift/config.toml`. Without a file it uses the defaults below.

```toml
[repos]
roots = ["~/code"]          # directories laid out as <root>/<owner>/<repo>
exclude = []                # owner, repo name, or owner/repo
fetch_concurrency = 8       # repos worked on at once
max_listed = 5              # untracked files or commits shown before "+N more"
```

Unknown keys are errors, so typos don't pass silently. `--config <path>` uses another file, which must exist.

## Development

Rust, pinned in `rust-toolchain.toml`. `SPEC.md` is the source of truth for what drift does and why.

Tools: `brew install rustup cargo-nextest cargo-deny`.

Before calling anything done, run the same four checks CI runs:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo nextest run
cargo deny check
```

Tests build real git repos in temp directories, including a local bare repo as the remote. Output is covered by [insta](https://insta.rs) snapshots in `src/snapshots/`; review changes with `cargo insta review` (`cargo install cargo-insta`) or by diffing the `.snap.new` files.

| Path | What's there |
|---|---|
| `src/git.rs` | the only place drift runs git, plus parsers for its output |
| `src/discovery.rs` | finds repos, worktrees, and default branches |
| `src/status.rs` | per-worktree status and state classification |
| `src/repos.rs` | the `repos` check: discover, filter, fetch, status |
| `src/pool.rs` | bounded worker pool |
| `src/output.rs` | tree view |
| `src/json.rs` | `--json` schema |
| `src/config.rs` | config file |
| `src/main.rs` | CLI flags, exit codes, printing |
| `tests/` | integration tests; `tests/common` builds fixture repos |

## License

MIT

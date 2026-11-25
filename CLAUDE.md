# drift

A Rust CLI that shows what exists on this machine but not on the remote, across every git repo and worktree under `~/code`. `SPEC.md` is the source of truth for what to build. Read it before starting any work.

## About the owner

- Tom is an experienced JS/TypeScript engineer and new to Rust. When you use a Rust idiom that has no JS counterpart (ownership, borrowing, lifetimes, traits, `?`, `Result`/`Option` combinators), explain it in a sentence or two in your summary, tied to the JS concept closest to it. Skip explanations for things that map directly.
- He uses this tool himself. Nobody else does.
- Machine: macOS on Apple Silicon. Shell commands must work with macOS BSD tools (no GNU-only flags).
- Repos live at `~/code/<owner>/<repo>`. Some are normal clones; some are bare repos with worktrees as subdirectories, including one for the default branch. drift itself lives at `~/code/tstapleton/drift`.

## Rules

- Build what `SPEC.md` describes, nothing more. Ideas go in the spec's Later section, not the code.
- If an implementation detail forces a change to a decision in the spec, stop and ask. Once agreed, update `SPEC.md` in the same change.
- Ask before adding a dependency that isn't listed in the spec's Development tooling section.
- drift never runs a git command that changes a repo, except `git fetch --prune`. Tests may create and change repos in temp directories only.
- No `unwrap`, `expect`, or `panic` outside tests. Errors go through `Result` to exit code 2 with a clear message.
- Every lint exception (`#[allow(...)]` / `#[expect(...)]`) needs a `reason = "..."`.
- Write the test first for parsers and state classification. Integration tests build real repos with real git in temp directories, including a local bare repo as the "remote."

## Before calling anything done

Run all four and fix what fails:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo nextest run
cargo deny check
```

If a snapshot changed, show the diff and explain why instead of accepting it without comment.

## Build order

Each step ends with passing checks and a commit.

1. **Scaffold.** `cargo init`, `rust-toolchain.toml` (current stable), the `[lints]` table and `clippy.toml` from the spec, `deny.toml`, `.gitignore`, and a GitHub Actions workflow that runs the four checks. A `drift` binary with `--help` and `--version` and an empty `repos` subcommand (clap).
2. **Git layer.** One module that runs `git` as a child process and returns typed results. All git calls go through it. Set `GIT_TERMINAL_PROMPT=0` and ssh `BatchMode=yes`. A test helper that builds fixture repos: normal clone, bare repo with worktrees, local bare remote.
3. **Discovery.** Find repos two levels below each root; list worktrees with `git worktree list --porcelain`; detect the default branch.
4. **Status.** Parse `git status --porcelain=v2 --branch -z`; classify each worktree into the spec's states; unpushed commits (against upstream, or `origin/<default>` when there is no upstream); last commit time; stash count per repo. Cover every state in the spec's table with a fixture test.
5. **Fetch.** Parallel `git fetch --prune` with a bounded pool; a failed fetch marks the repo and carries on.
6. **Output.** Tree view grouped by owner, color rules, relative time with an injected clock, capped lists. Snapshot tests with `insta`.
7. **JSON, exit codes, filters.** The JSON envelope, exit codes 0/1/2, owner and repo filters, bare `drift` running every check.
8. **Config.** `~/.config/drift/config.toml` (respecting `XDG_CONFIG_HOME`), `[repos]` table, unknown keys are errors, `--config` override.

After step 8, run `drift` against the real `~/code` and report anything that looks wrong.

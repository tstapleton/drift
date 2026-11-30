# drift

A Rust CLI that shows what exists on this machine but nowhere else: git repos and worktrees under `~/code` compared with their remotes (`drift repos`), dotfiles under `~` compared with the dotfiles repo (`drift dotfiles`), and installed software compared with its Brewfile (`drift software`). `SPEC.md` is the source of truth for what to build. Read it before starting any work.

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
- `drift dotfiles adopt` is the only command that changes files: it moves files into the dotfiles repo and links them back, after asking.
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

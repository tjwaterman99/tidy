# AGENTS.md

Rust CLI (`tidy`). One binary, no async. Read `README.md` first for what it does.

- `src/main.rs`: clap definitions and dispatch.
- `src/commands.rs`: `run`, `undo`, `status`, `init`, and everything they print.
- `src/plan.rs`: decides what to move (strays, old downloads). Never touches the file system.
- `src/fsops.rs`: the no-replace rename and the ` (n)` naming. The only place that moves files.
- `src/journal.rs`: `moves.jsonl` and `runs.jsonl`.
- `src/config.rs`: the config file, its defaults (`DEFAULT_CONFIG` must parse to them), and `Ctx`
  (home, paths, clock).

## Build, test, lint

```
cargo build
cargo test
cargo fmt --check && cargo clippy --all-targets -- -D warnings
```

Run all three before pushing; CI runs the same on Linux only, so macOS is covered by running
them locally.

## Releasing

`.github/workflows/release.yml` runs on a `vX.Y.Z` tag: it checks the tag against `Cargo.toml`,
tests, builds four targets, publishes a GitHub release, and writes `Formula/tidy.rb` to
`tjwaterman99/homebrew-tap` with `packaging/formula.sh` (pushed with the `TAP_DEPLOY_KEY` secret).
Rehearse with a `-rc.N` tag: it publishes a pre-release and skips the tap.

The formula declares a `service` with `run_type :cron` that runs `tidy run` at 03:00, so the
install cycle is `brew install tjwaterman99/tap/tidy` then `brew services start tidy`.

## Rules

- **tidy never deletes or overwrites.** Every move goes through `fsops::move_unique`. The only
  removal is `remove_dir` of a dated Inbox/Archive folder that undo just emptied.
- **Dot entries are never touched**, at the top of home or in Downloads.
- **Log before you forget.** A move is appended to `moves.jsonl` right after the rename, so an
  interrupted run can still be undone.
- **Report mode changes nothing** except appending to `runs.jsonl`. Keep that tested.
- Symlinks are never followed: use `symlink_metadata`, and move the link itself.
- Tests must not touch the real home directory. `tests/cli.rs` runs the real binary with `HOME`
  pointed at a temp directory and `TIDY_NOW` set ahead so new files look old.

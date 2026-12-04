# tidy

tidy keeps the top of your home directory, your Downloads folder and your Desktop tidy. It runs once a night as
a Homebrew service, never deletes anything, and logs every move so the last run can be undone.

```
$ tidy init                 # writes ~/.config/tidy/config.toml, in report mode
$ tidy run --dry-run
2026-11-28T03:00:00-05:00 tidy 0.1.0 run 20261128-030000000-4242 (report mode)
would move  ~/notes.txt -> ~/Documents/Inbox/2026-11-28/notes.txt  (stray)
would move  ~/Downloads/invoice.pdf -> ~/Documents/Archive/2026-10/invoice.pdf  (old download)
would move  ~/Desktop/Screenshot 2026-11-19 at 09.12.03.png -> ~/Documents/Archive/2026-11/Screenshot 2026-11-19 at 09.12.03.png  (old desktop item)
tidy: would move 3, 0 errors. Nothing was changed.

$ brew services start tidy  # runs `tidy run` at 03:00 every night
```

## What it moves

- **Strays at the top of your home directory** go to `~/Documents/Inbox/<YYYY-MM-DD>/`. A stray is
  any file or folder that is not a dotfile or dot-folder and not in the allowlist: Applications,
  Desktop, Documents, Downloads, Library, Movies, Music, Pictures, Public, Repos, Worktrees, plus
  any names you add. Matching ignores case, as macOS file systems do.
- **Items in `~/Downloads` untouched for 14 days** go to `~/Documents/Archive/<YYYY-MM>/`, by the
  month they were last touched. "Untouched" uses the later of the modification time and the inode
  change time, which also changes when a file is downloaded or moved into the folder, so it stands
  in for Finder's "Date Added". Unfinished downloads (`.crdownload`, `.download`, `.part`) are never
  moved; once they are older than the cutoff, `tidy status` lists them.
- **Items on `~/Desktop` untouched for 7 days** (screenshots, mostly) go to the same archive, the
  same way.

What it leaves alone, always:

- Dotfiles and dot-folders, everywhere, and items Finder hides (the `hidden` flag).
- Anything changed in the last hour.
- What a symlink points to: a stray symlink is moved as a link.

## Safety

- **Nothing is deleted or overwritten.** If the destination name is taken, tidy uses `name (2).ext`,
  `name (3).ext`, and so on. The move is a single no-replace rename (`renamex_np(RENAME_EXCL)` on
  macOS, `renameat2(RENAME_NOREPLACE)` on Linux), so a file that appears at the last moment is not
  replaced either.
- **Every move is logged** to `~/.local/state/tidy/moves.jsonl` as soon as it happens, with the run
  id, the old and new path and the time.
- **`tidy undo`** puts back what the most recent run moved (or `--run <id>`). It skips anything that
  is no longer where tidy put it, restores under a numbered name if the original name was taken
  meanwhile, and says what it did. `tidy undo --dry-run` shows the plan first.
- **Report mode is the default.** It logs what tidy would move and changes nothing. Switch to
  `mode = "move"` when the nightly reports look right.

## Commands

| Command | What it does |
|---|---|
| `tidy run [--dry-run]` | Moves strays, old downloads and old Desktop items, or lists them in report mode. `--dry-run` forces report mode. |
| `tidy status` | The config, the last run and what it moved or would move, and anything needing attention. |
| `tidy undo [--run <id>] [--dry-run]` | Puts back what a run moved. |
| `tidy init` | Writes a commented default config if there is none. |

`--config <file>` points any command at another config file.

## Configuration

`~/.config/tidy/config.toml`; every key is optional:

```toml
mode = "report"            # or "move"
allow = ["Code", "Zotero"] # added to the built-in allowlist
downloads_days = 14
desktop_days = 7
inbox = "~/Documents/Inbox"
archive = "~/Documents/Archive"
downloads = "~/Downloads"
desktop = "~/Desktop"
```

Unknown keys are an error, so a typo stops the run instead of being ignored.

## Install

```
brew install tjwaterman99/tap/tidy
tidy init
brew services start tidy
```

The service runs `tidy run` at 03:00 (`run_type :cron`). launchd runs a missed time when the Mac
wakes from sleep, but not after it was shut down. Output goes to
`$(brew --prefix)/var/log/tidy.log`.

## Files

| Path | What |
|---|---|
| `~/.config/tidy/config.toml` | Settings |
| `~/.local/state/tidy/moves.jsonl` | One line per move (and per undo) |
| `~/.local/state/tidy/runs.jsonl` | One summary per run, including what report mode would move |

`TIDY_STATE_DIR` moves the two logs; `TIDY_NOW` (an RFC 3339 time) fixes the clock. Both exist for
tests and rehearsals.

//! Runs the real binary against a fake home directory in a temp dir.
//!
//! Freshly created files are brand new, and tidy leaves anything changed in the
//! last hour alone, so most runs set `TIDY_NOW` 20 days ahead: every file made
//! by a test then looks 20 days old.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local, SecondsFormat};

struct Home {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    now: DateTime<Local>,
}

impl Home {
    fn new() -> Home {
        let tmp = tempfile::tempdir().unwrap();
        // Canonical, so paths printed by tidy match (macOS /var -> /private/var).
        let root = tmp.path().canonicalize().unwrap();
        for d in ["Documents", "Downloads", "Library", "Desktop"] {
            fs::create_dir(root.join(d)).unwrap();
        }
        Home {
            _tmp: tmp,
            root,
            now: Local::now() + chrono::Duration::days(20),
        }
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.p(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        p
    }

    fn config(&self, text: &str) {
        self.write(".config/tidy/config.toml", text);
    }

    fn tidy(&self, args: &[&str]) -> Output {
        let out = Command::new(env!("CARGO_BIN_EXE_tidy"))
            .args(args)
            .env("HOME", &self.root)
            .env_remove("TIDY_STATE_DIR")
            .env(
                "TIDY_NOW",
                self.now.to_rfc3339_opts(SecondsFormat::Secs, false),
            )
            .output()
            .unwrap();
        eprintln!(
            "$ tidy {}\n{}{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.tidy(args);
        assert!(out.status.success(), "tidy {args:?} failed");
        String::from_utf8(out.stdout).unwrap()
    }

    fn inbox(&self) -> PathBuf {
        self.p("Documents/Inbox")
            .join(self.now.format("%Y-%m-%d").to_string())
    }

    /// Every path under the home directory except tidy's own state.
    fn tree(&self) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                let rel = p.strip_prefix(root).unwrap().display().to_string();
                if rel == ".local" {
                    continue;
                }
                out.push(rel);
                let meta = p.symlink_metadata().unwrap();
                if meta.is_dir() {
                    walk(&p, root, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &self.root, &mut out);
        out.sort();
        out
    }

    fn moves_log(&self) -> String {
        fs::read_to_string(self.p(".local/state/tidy/moves.jsonl")).unwrap_or_default()
    }
}

fn set_mtime(p: &Path, t: SystemTime) {
    fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

#[test]
fn strays_move_to_the_inbox_and_everything_else_stays() {
    let h = Home::new();
    h.config("mode = \"move\"\nallow = [\"Code\"]\n");
    h.write("stray.txt", "s");
    h.write("Old Project/main.rs", "fn main() {}");
    h.write(".zshrc", "z");
    h.write(".config/thing/x", "x");
    fs::create_dir(h.p("Code")).unwrap();
    fs::create_dir(h.p("code-notes")).unwrap(); // not "Code": a stray
    fs::create_dir(h.p("repos")).unwrap(); // "Repos" in another case: allowed
    std::os::unix::fs::symlink(h.p("Documents"), h.p("docs-link")).unwrap();

    let out = h.ok(&["run"]);
    assert!(out.contains("moved"), "{out}");

    let inbox = h.inbox();
    assert_eq!(fs::read_to_string(inbox.join("stray.txt")).unwrap(), "s");
    assert!(inbox.join("Old Project/main.rs").is_file());
    assert!(inbox.join("code-notes").is_dir());
    let link = inbox.join("docs-link");
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
    for kept in [
        ".zshrc",
        ".config/thing/x",
        "Code",
        "repos",
        "Documents",
        "Library",
        "Desktop",
        "Downloads",
    ] {
        assert!(h.p(kept).exists(), "{kept} should stay");
    }
    assert!(!h.p("stray.txt").exists());
    let log = h.moves_log();
    assert_eq!(log.lines().count(), 4, "{log}");
    assert!(log.contains("\"reason\":\"stray\""));
}

#[test]
fn report_mode_changes_nothing() {
    let h = Home::new();
    h.write("stray.txt", "s");
    h.write("Downloads/old.zip", "z");
    let before = h.tree();

    // No config file: the default mode is report.
    let out = h.ok(&["run"]);
    assert!(
        out.contains("would move  ~/stray.txt -> ~/Documents/Inbox/"),
        "{out}"
    );
    assert!(
        out.contains("~/Downloads/old.zip -> ~/Documents/Archive/"),
        "{out}"
    );
    assert!(out.contains("Nothing was changed."));
    assert_eq!(h.tree(), before);
    assert_eq!(h.moves_log(), "");

    // --dry-run wins over mode = "move".
    h.config("mode = \"move\"\n");
    let before = h.tree();
    h.ok(&["run", "--dry-run"]);
    assert_eq!(h.tree(), before);
    assert_eq!(h.moves_log(), "");

    let status = h.ok(&["status"]);
    assert!(status.contains("report mode"), "{status}");
    assert!(status.contains("would move 2:"), "{status}");
}

#[test]
fn downloads_older_than_the_cutoff_are_archived() {
    let h = Home::new();
    h.config("mode = \"move\"\n");
    h.write("Downloads/old.pdf", "old");
    h.write("Downloads/old folder/a.txt", "a");
    let recent = h.write("Downloads/recent.pdf", "r");
    set_mtime(
        &recent,
        SystemTime::from(h.now) - Duration::from_secs(5 * 86_400),
    );
    let fresh = h.write("Downloads/just-now.pdf", "j");
    set_mtime(&fresh, SystemTime::from(h.now) - Duration::from_secs(60));
    h.write("Downloads/movie.mp4.crdownload", "partial");
    h.write("Downloads/big.iso.part", "partial");
    h.write("Downloads/.DS_Store", "ds");

    let out = h.ok(&["run"]);
    assert!(out.contains("unfinished download"), "{out}");

    let archive = h.p("Documents/Archive");
    let months: Vec<_> = fs::read_dir(&archive)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(months.len(), 1);
    let month = &months[0];
    assert!(month.join("old.pdf").is_file());
    assert!(month.join("old folder/a.txt").is_file());
    for kept in [
        "recent.pdf",
        "just-now.pdf",
        "movie.mp4.crdownload",
        "big.iso.part",
        ".DS_Store",
    ] {
        assert!(h.p("Downloads").join(kept).exists(), "{kept} should stay");
    }

    let status = h.ok(&["status"]);
    assert!(status.contains("Needs attention"), "{status}");
    assert!(status.contains("movie.mp4.crdownload"), "{status}");
}

#[test]
fn desktop_items_older_than_a_week_are_archived() {
    let h = Home::new();
    h.config("mode = \"move\"\n");
    let old = h.write("Desktop/Screenshot 2026-12-03 at 16.44.10.png", "png");
    set_mtime(
        &old,
        SystemTime::from(h.now) - Duration::from_secs(8 * 86_400),
    );
    let recent = h.write("Desktop/Screenshot 2026-12-04 at 11.04.56.png", "png");
    set_mtime(
        &recent,
        SystemTime::from(h.now) - Duration::from_secs(5 * 86_400),
    );
    h.write("Desktop/.DS_Store", "ds");
    h.write("Desktop/.localized", "");

    let out = h.ok(&["run"]);
    assert!(out.contains("old desktop item"), "{out}");

    let months: Vec<_> = fs::read_dir(h.p("Documents/Archive"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(months.len(), 1);
    assert!(
        months[0]
            .join("Screenshot 2026-12-03 at 16.44.10.png")
            .is_file()
    );
    for kept in [
        "Screenshot 2026-12-04 at 11.04.56.png",
        ".DS_Store",
        ".localized",
    ] {
        assert!(h.p("Desktop").join(kept).exists(), "{kept} should stay");
    }

    h.ok(&["undo"]);
    assert!(
        h.p("Desktop/Screenshot 2026-12-03 at 16.44.10.png")
            .is_file()
    );

    h.config("mode = \"move\"\ndesktop_days = 30\n");
    h.ok(&["run"]);
    assert!(
        h.p("Desktop/Screenshot 2026-12-03 at 16.44.10.png")
            .exists()
    );
}

#[test]
fn the_cutoff_is_configurable() {
    let h = Home::new();
    h.config("mode = \"move\"\ndownloads_days = 30\n");
    h.write("Downloads/old.pdf", "old");
    h.ok(&["run"]);
    assert!(h.p("Downloads/old.pdf").exists());

    h.config("mode = \"move\"\ndownloads_days = 10\n");
    h.ok(&["run"]);
    assert!(!h.p("Downloads/old.pdf").exists());
}

#[test]
fn strays_changed_in_the_last_hour_wait() {
    let mut h = Home::new();
    h.now = Local::now();
    h.config("mode = \"move\"\n");
    h.write("being-written.log", "...");
    let out = h.ok(&["run"]);
    assert!(out.contains("changed in the last hour"), "{out}");
    assert!(h.p("being-written.log").exists());
}

#[test]
fn collisions_get_a_number_and_nothing_is_overwritten() {
    let h = Home::new();
    h.config("mode = \"move\"\n");
    let inbox = h.inbox();
    fs::create_dir_all(&inbox).unwrap();
    fs::write(inbox.join("notes.txt"), "earlier").unwrap();
    fs::write(inbox.join("notes (2).txt"), "earlier 2").unwrap();
    h.write("notes.txt", "today");

    h.ok(&["run"]);
    assert_eq!(
        fs::read_to_string(inbox.join("notes.txt")).unwrap(),
        "earlier"
    );
    assert_eq!(
        fs::read_to_string(inbox.join("notes (2).txt")).unwrap(),
        "earlier 2"
    );
    assert_eq!(
        fs::read_to_string(inbox.join("notes (3).txt")).unwrap(),
        "today"
    );
}

#[test]
fn undo_restores_the_last_run_and_skips_what_is_gone() {
    let h = Home::new();
    h.config("mode = \"move\"\n");
    h.write("a.txt", "a");
    h.write("b.txt", "b");
    h.write("c.txt", "c");
    h.write("Downloads/old.zip", "z");
    h.ok(&["run"]);
    let inbox = h.inbox();
    assert!(inbox.join("a.txt").exists());

    // Since the run: b.txt was taken out of the inbox by hand, and a new
    // c.txt appeared where the old one was.
    fs::rename(inbox.join("b.txt"), h.p("Desktop/b.txt")).unwrap();
    h.write("c.txt", "new c");

    let out = h.ok(&["undo", "--dry-run"]);
    assert!(out.contains("would restore"), "{out}");
    assert!(inbox.join("a.txt").exists());

    let out = h.ok(&["undo"]);
    assert!(out.contains("restored 3, skipped 1"), "{out}");
    assert!(out.contains("no longer there"), "{out}");
    assert_eq!(fs::read_to_string(h.p("a.txt")).unwrap(), "a");
    assert_eq!(fs::read_to_string(h.p("c.txt")).unwrap(), "new c");
    assert_eq!(fs::read_to_string(h.p("c (2).txt")).unwrap(), "c");
    assert_eq!(fs::read_to_string(h.p("Downloads/old.zip")).unwrap(), "z");
    assert!(h.p("Desktop/b.txt").exists());
    assert!(!inbox.exists(), "the emptied dated folder is removed");

    let out = h.ok(&["undo"]);
    assert!(out.contains("nothing to undo"), "{out}");
    let status = h.ok(&["status"]);
    assert!(status.contains("last undo"), "{status}");
}

#[test]
fn undo_a_chosen_run() {
    let mut h = Home::new();
    h.config("mode = \"move\"\n");
    h.write("first.txt", "1");
    h.ok(&["run"]);
    let first_run = h
        .moves_log()
        .lines()
        .next()
        .and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .map(|v| v["run"].as_str().unwrap().to_string())
        .unwrap();
    h.now += chrono::Duration::seconds(5);
    h.write("second.txt", "2");
    h.ok(&["run"]);

    h.ok(&["undo", "--run", &first_run]);
    assert!(h.p("first.txt").exists());
    assert!(!h.p("second.txt").exists());

    let out = h.tidy(&["undo", "--run", &first_run]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already undone"));

    // The most recent run not yet undone is the second one.
    h.ok(&["undo"]);
    assert!(h.p("second.txt").exists());
}

#[test]
fn init_writes_a_default_config_once() {
    let h = Home::new();
    let status = h.ok(&["status"]);
    assert!(status.contains("no config file"), "{status}");
    assert!(status.contains("never"), "{status}");

    let out = h.ok(&["init"]);
    assert!(out.contains("wrote ~/.config/tidy/config.toml"), "{out}");
    let path = h.p(".config/tidy/config.toml");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("mode = \"report\""));

    fs::write(&path, "mode = \"move\"\n").unwrap();
    let out = h.ok(&["init"]);
    assert!(out.contains("already exists"), "{out}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "mode = \"move\"\n");
}

#[test]
fn a_bad_config_stops_the_run() {
    let h = Home::new();
    h.config("mode = \"delete\"\n");
    h.write("stray.txt", "s");
    let out = h.tidy(&["run"]);
    assert!(!out.status.success());
    assert!(h.p("stray.txt").exists());
}

#[test]
fn version_and_help() {
    let h = Home::new();
    assert!(h.ok(&["--version"]).contains(env!("CARGO_PKG_VERSION")));
    let help = h.ok(&["--help"]);
    for cmd in ["run", "status", "undo", "init"] {
        assert!(help.contains(cmd), "{help}");
    }
}

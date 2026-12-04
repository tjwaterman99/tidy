//! Deciding what to move: strays at the top of the home directory, and old
//! items in Downloads and on the Desktop. Nothing here changes the file system.

use std::collections::HashSet;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::config::{Config, Ctx};
use crate::fsops::numbered;

/// Suffixes of downloads that are still in progress (Chrome, Safari, Firefox).
pub const PARTIAL_SUFFIXES: &[&str] = &[".crdownload", ".download", ".part"];

/// Anything changed more recently than this is left alone, whatever the settings.
pub const MIN_AGE: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    Stray,
    Download,
    Desktop,
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Reason::Stray => "stray",
            Reason::Download => "old download",
            Reason::Desktop => "old desktop item",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skip {
    pub path: PathBuf,
    pub why: String,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub moves: Vec<Move>,
    /// Things worth a look that tidy will not move (eg stale partial downloads).
    pub skipped: Vec<Skip>,
    pub errors: Vec<String>,
}

pub fn build(cfg: &Config, ctx: &Ctx) -> Plan {
    let mut plan = Plan::default();
    let mut claimed = HashSet::new();
    strays(cfg, ctx, &mut plan, &mut claimed);
    old_items(
        &cfg.downloads,
        cfg.downloads_days,
        Reason::Download,
        cfg,
        ctx,
        &mut plan,
        &mut claimed,
    );
    old_items(
        &cfg.desktop,
        cfg.desktop_days,
        Reason::Desktop,
        cfg,
        ctx,
        &mut plan,
        &mut claimed,
    );
    plan
}

/// Case-insensitive, as APFS and HFS+ are by default.
fn fold(name: &str) -> String {
    name.to_lowercase()
}

fn allowed_names(cfg: &Config, ctx: &Ctx) -> HashSet<String> {
    let mut names: HashSet<String> = cfg.allow.iter().map(|n| fold(n)).collect();
    // A destination placed directly in the home directory is never a stray.
    for dir in [&cfg.inbox, &cfg.archive, &cfg.downloads, &cfg.desktop] {
        if dir.parent() == Some(ctx.home.as_path())
            && let Some(name) = dir.file_name()
        {
            names.insert(fold(&name.to_string_lossy()));
        }
    }
    names
}

fn strays(cfg: &Config, ctx: &Ctx, plan: &mut Plan, claimed: &mut HashSet<String>) {
    let allowed = allowed_names(cfg, ctx);
    let dest = cfg.inbox.join(ctx.now.format("%Y-%m-%d").to_string());
    for (path, name, meta) in entries(&ctx.home, plan) {
        if name.starts_with('.') || allowed.contains(&fold(&name)) || hidden(&meta) {
            continue;
        }
        if changed_within(&meta, ctx, MIN_AGE) {
            plan.skipped.push(Skip {
                path,
                why: "changed in the last hour".into(),
            });
            continue;
        }
        let to = free_name(&dest, &name, claimed);
        plan.moves.push(Move {
            from: path,
            to,
            reason: Reason::Stray,
        });
    }
}

/// Items in `dir` (Downloads or the Desktop) untouched for `days` move to
/// `<archive>/<YYYY-MM>/`. Unfinished downloads are never moved, wherever they are.
fn old_items(
    dir: &Path,
    days: u64,
    reason: Reason,
    cfg: &Config,
    ctx: &Ctx,
    plan: &mut Plan,
    claimed: &mut HashSet<String>,
) {
    if !dir.is_dir() {
        return;
    }
    let cutoff = Duration::from_secs(days * 86_400).max(MIN_AGE);
    for (path, name, meta) in entries(dir, plan) {
        if name.starts_with('.') || hidden(&meta) {
            continue;
        }
        let old = !changed_within(&meta, ctx, cutoff);
        let lower = name.to_lowercase();
        if PARTIAL_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
            if old {
                plan.skipped.push(Skip {
                    path,
                    why: format!("unfinished download, untouched for over {days} days"),
                });
            }
            continue;
        }
        if !old {
            continue;
        }
        let month = DateTime::<Local>::from(last_change(&meta)).format("%Y-%m");
        let to = free_name(&cfg.archive.join(month.to_string()), &name, claimed);
        plan.moves.push(Move {
            from: path,
            to,
            reason,
        });
    }
}

/// The entries of `dir`, sorted, with metadata of the entry itself (a symlink
/// is never followed). Unreadable entries are recorded as errors.
fn entries(dir: &Path, plan: &mut Plan) -> Vec<(PathBuf, String, Metadata)> {
    let mut out = Vec::new();
    let read = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) => {
            plan.errors
                .push(format!("cannot read {}: {e}", dir.display()));
            return out;
        }
    };
    for entry in read {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                plan.errors
                    .push(format!("cannot read {}: {e}", dir.display()));
                continue;
            }
        };
        let path = entry.path();
        match path.symlink_metadata() {
            Ok(meta) => {
                let name = entry.file_name().to_string_lossy().into_owned();
                out.push((path, name, meta));
            }
            Err(e) => plan
                .errors
                .push(format!("cannot inspect {}: {e}", path.display())),
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The later of the content change (mtime) and the inode change (ctime). An
/// item moved or downloaded into a folder gets a new ctime, so this stands in
/// for the "date added" Finder shows, and errs toward keeping things longer.
fn last_change(meta: &Metadata) -> SystemTime {
    use std::os::unix::fs::MetadataExt;
    let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
    let ctime = UNIX_EPOCH + Duration::from_secs(meta.ctime().max(0) as u64);
    mtime.max(ctime)
}

fn changed_within(meta: &Metadata, ctx: &Ctx, window: Duration) -> bool {
    let now = SystemTime::from(ctx.now);
    match now.duration_since(last_change(meta)) {
        Ok(age) => age < window,
        Err(_) => true, // in the future: treat as brand new
    }
}

/// Items Finder hides (the `hidden` flag) are left alone, like dotfiles.
#[cfg(target_os = "macos")]
fn hidden(meta: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    meta.st_flags() & libc::UF_HIDDEN != 0
}

#[cfg(not(target_os = "macos"))]
fn hidden(_meta: &Metadata) -> bool {
    false
}

/// The first of `name`, `name (2)`... that neither exists in `dir` nor was
/// already picked in this plan. The real move re-checks atomically.
fn free_name(dir: &Path, name: &str, claimed: &mut HashSet<String>) -> PathBuf {
    let mut n = 1;
    loop {
        let candidate = dir.join(numbered(name, n));
        let key = fold(&candidate.to_string_lossy());
        if candidate.symlink_metadata().is_err() && !claimed.contains(&key) {
            claimed.insert(key);
            return candidate;
        }
        n += 1;
    }
}

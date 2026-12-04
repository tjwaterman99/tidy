//! `tidy run`, `tidy undo`, `tidy status` and `tidy init`.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, SecondsFormat};

use crate::config::{Config, Ctx, DEFAULT_CONFIG, Mode};
use crate::fsops::move_unique;
use crate::journal::{self, Kind, MoveRecord, RunRecord};
use crate::plan::{self, Move};

fn stamp(t: DateTime<Local>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, false)
}

fn run_id(ctx: &Ctx) -> String {
    // Milliseconds plus the pid keep ids unique across quick successive runs.
    format!(
        "{}-{}",
        ctx.now.format("%Y%m%d-%H%M%S%3f"),
        std::process::id()
    )
}

/// Returns false if anything failed, so the exit status shows it.
pub fn run(ctx: &Ctx, dry_run: bool) -> Result<bool> {
    let cfg = Config::load(ctx)?;
    let mode = if dry_run { Mode::Report } else { cfg.mode };
    let id = run_id(ctx);
    println!(
        "{} tidy {} run {id} ({mode} mode{})",
        stamp(ctx.now),
        env!("CARGO_PKG_VERSION"),
        if cfg.source.is_none() {
            ", no config file"
        } else {
            ""
        }
    );

    let plan = plan::build(&cfg, ctx);
    let mut record = RunRecord {
        run: id.clone(),
        command: "run".into(),
        started: stamp(ctx.now),
        finished: String::new(),
        mode,
        moved: Vec::new(),
        would_move: Vec::new(),
        skipped: plan.skipped.clone(),
        errors: plan.errors.clone(),
        undo_of: None,
    };

    for m in &plan.moves {
        match mode {
            Mode::Report => {
                println!(
                    "would move  {} -> {}  ({})",
                    ctx.show(&m.from),
                    ctx.show(&m.to),
                    m.reason
                );
                record.would_move.push(m.clone());
            }
            Mode::Move => match execute(ctx, &id, m) {
                Ok(done) => {
                    println!(
                        "moved       {} -> {}  ({})",
                        ctx.show(&done.from),
                        ctx.show(&done.to),
                        done.reason
                    );
                    record.moved.push(done);
                }
                Err(e) => {
                    let msg = format!("cannot move {}: {e:#}", ctx.show(&m.from));
                    eprintln!("error       {msg}");
                    record.errors.push(msg);
                }
            },
        }
    }
    for s in &plan.skipped {
        println!("left alone  {}  ({})", ctx.show(&s.path), s.why);
    }
    for e in &plan.errors {
        eprintln!("error       {e}");
    }

    record.finished = stamp(Local::now().max(ctx.now));
    journal::append(&ctx.runs_log(), &record)?;

    let n = record.moved.len() + record.would_move.len();
    let verb = if mode == Mode::Report {
        "would move"
    } else {
        "moved"
    };
    let tail = if mode == Mode::Report {
        " Nothing was changed."
    } else if n > 0 {
        " `tidy undo` puts them back."
    } else {
        ""
    };
    println!(
        "tidy: {verb} {n}, {} error{}.{tail}",
        record.errors.len(),
        if record.errors.len() == 1 { "" } else { "s" }
    );
    Ok(record.errors.is_empty())
}

/// Moves one item, landing on a free name, and logs it at once.
fn execute(ctx: &Ctx, run: &str, m: &Move) -> Result<Move> {
    let dir = m.to.parent().context("destination has no parent")?;
    let name = m
        .from
        .file_name()
        .context("source has no name")?
        .to_string_lossy()
        .into_owned();
    let to = move_unique(&m.from, dir, &name)?;
    let done = Move {
        from: m.from.clone(),
        to,
        reason: m.reason,
    };
    let line = MoveRecord {
        run: run.to_string(),
        ts: stamp(Local::now()),
        kind: Kind::Move,
        from: done.from.clone(),
        to: done.to.clone(),
        reason: Some(format!("{:?}", done.reason).to_lowercase()),
        undo_of: None,
    };
    journal::append(&ctx.moves_log(), &line)?;
    Ok(done)
}

pub fn undo(ctx: &Ctx, run: Option<String>, dry_run: bool) -> Result<bool> {
    let cfg = Config::load(ctx)?;
    let records: Vec<MoveRecord> = journal::read(&ctx.moves_log())?;
    let undone: HashSet<&str> = records
        .iter()
        .filter_map(|r| r.undo_of.as_deref())
        .collect();
    let target = match run {
        Some(id) => {
            if !records.iter().any(|r| r.kind == Kind::Move && r.run == id) {
                bail!("run {id} moved nothing (see {})", ctx.moves_log().display());
            }
            if undone.contains(id.as_str()) {
                bail!("run {id} was already undone");
            }
            id
        }
        None => match records
            .iter()
            .rev()
            .find(|r| r.kind == Kind::Move && !undone.contains(r.run.as_str()))
        {
            Some(r) => r.run.clone(),
            None => {
                println!("tidy: nothing to undo");
                return Ok(true);
            }
        },
    };

    let id = run_id(ctx);
    let verb = if dry_run { "would restore" } else { "restored" };
    println!("{} tidy undo of run {target}", stamp(ctx.now));
    let mut restored = Vec::new();
    let mut skipped = Vec::new();
    let mut errors = Vec::new();
    let moves: Vec<&MoveRecord> = records
        .iter()
        .filter(|r| r.kind == Kind::Move && r.run == target)
        .collect();
    for r in moves.into_iter().rev() {
        if r.to.symlink_metadata().is_err() {
            println!("skipped     {}  (no longer there)", ctx.show(&r.to));
            skipped.push(plan::Skip {
                path: r.to.clone(),
                why: "no longer at its destination".into(),
            });
            continue;
        }
        if dry_run {
            println!("{verb}  {} -> {}", ctx.show(&r.to), ctx.show(&r.from));
            continue;
        }
        match restore(ctx, &cfg, &id, &target, r) {
            Ok(back) => {
                let note = if back != r.from {
                    format!("  (original name taken, restored as {})", ctx.show(&back))
                } else {
                    String::new()
                };
                println!(
                    "{verb}    {} -> {}{note}",
                    ctx.show(&r.to),
                    ctx.show(&r.from)
                );
                restored.push(Move {
                    from: r.to.clone(),
                    to: back,
                    reason: plan::Reason::Stray,
                });
            }
            Err(e) => {
                let msg = format!("cannot restore {}: {e:#}", ctx.show(&r.to));
                eprintln!("error       {msg}");
                errors.push(msg);
            }
        }
    }
    if dry_run {
        println!("tidy: dry run, nothing was changed.");
        return Ok(true);
    }
    journal::append(
        &ctx.runs_log(),
        &RunRecord {
            run: id,
            command: "undo".into(),
            started: stamp(ctx.now),
            finished: stamp(Local::now().max(ctx.now)),
            mode: Mode::Move,
            moved: restored.clone(),
            would_move: Vec::new(),
            skipped: skipped.clone(),
            errors: errors.clone(),
            undo_of: Some(target),
        },
    )?;
    println!(
        "tidy: restored {}, skipped {}, {} error{}.",
        restored.len(),
        skipped.len(),
        errors.len(),
        if errors.len() == 1 { "" } else { "s" }
    );
    Ok(errors.is_empty())
}

fn restore(
    ctx: &Ctx,
    cfg: &Config,
    id: &str,
    target: &str,
    r: &MoveRecord,
) -> Result<std::path::PathBuf> {
    let dir = r.from.parent().context("original path has no parent")?;
    let name = r
        .from
        .file_name()
        .context("original path has no name")?
        .to_string_lossy()
        .into_owned();
    let back = move_unique(&r.to, dir, &name)?;
    journal::append(
        &ctx.moves_log(),
        &MoveRecord {
            run: id.to_string(),
            ts: stamp(Local::now()),
            kind: Kind::Undo,
            from: r.to.clone(),
            to: back.clone(),
            reason: None,
            undo_of: Some(target.to_string()),
        },
    )?;
    // Drop the dated folder tidy made if this emptied it; remove_dir refuses
    // anything that still has contents.
    if let Some(parent) = r.to.parent()
        && (parent.parent() == Some(cfg.inbox.as_path())
            || parent.parent() == Some(cfg.archive.as_path()))
    {
        let _ = std::fs::remove_dir(parent);
    }
    Ok(back)
}

pub fn status(ctx: &Ctx) -> Result<()> {
    let cfg = Config::load(ctx)?;
    let runs: Vec<RunRecord> = journal::read(&ctx.runs_log())?;
    let last_run = runs.iter().rev().find(|r| r.command == "run");
    let last_undo = runs.iter().rev().find(|r| r.command == "undo");
    let mut attention: Vec<String> = Vec::new();

    println!("tidy {}", env!("CARGO_PKG_VERSION"));
    match &cfg.source {
        Some(p) => println!("config     {} (mode: {})", ctx.show(p), cfg.mode),
        None => {
            println!(
                "config     none at {}, using defaults (mode: {})",
                ctx.show(&ctx.config_path),
                cfg.mode
            );
            attention.push("no config file: run `tidy init` to write one".into());
        }
    }
    println!("inbox      {}/<date>", ctx.show(&cfg.inbox));
    println!(
        "archive    {}/<month>  (Downloads older than {} days, Desktop older than {} days)",
        ctx.show(&cfg.archive),
        cfg.downloads_days,
        cfg.desktop_days
    );
    println!("move log   {}", ctx.show(&ctx.moves_log()));

    match last_run {
        None => {
            println!("last run   never");
            attention.push("tidy has never run: `tidy run --dry-run` to preview".into());
        }
        Some(r) => {
            let when = DateTime::parse_from_rfc3339(&r.started)
                .map(|t| t.with_timezone(&Local))
                .ok();
            let since = when.map(|t| ago(ctx.now - t)).unwrap_or_default();
            println!(
                "last run   {} ({since}), {} mode, run {}",
                r.started, r.mode, r.run
            );
            list(ctx, "moved", &r.moved);
            list(ctx, "would move", &r.would_move);
            if r.moved.is_empty() && r.would_move.is_empty() {
                println!("           nothing to move");
            }
            if let Some(t) = when
                && ctx.now - t > chrono::Duration::hours(36)
            {
                attention.push(format!(
                    "the last run was {}: is the service running? (`brew services start tidy`)",
                    ago(ctx.now - t)
                ));
            }
            for s in &r.skipped {
                attention.push(format!("{}: {}", ctx.show(&s.path), s.why));
            }
            for e in &r.errors {
                attention.push(e.clone());
            }
            if r.mode == Mode::Report && !r.would_move.is_empty() {
                println!("           report mode: set mode = \"move\" in the config to move them");
            }
        }
    }
    if let Some(u) = last_undo {
        println!(
            "last undo  {} of run {}: restored {}, skipped {}",
            u.started,
            u.undo_of.as_deref().unwrap_or("?"),
            u.moved.len(),
            u.skipped.len()
        );
        for e in &u.errors {
            attention.push(e.clone());
        }
    }

    if attention.is_empty() {
        println!("\nNothing needs attention.");
    } else {
        println!("\nNeeds attention");
        for a in attention {
            println!("  {a}");
        }
    }
    Ok(())
}

fn list(ctx: &Ctx, label: &str, moves: &[Move]) {
    if moves.is_empty() {
        return;
    }
    println!("           {label} {}:", moves.len());
    for m in moves {
        println!("             {} -> {}", ctx.show(&m.from), ctx.show(&m.to));
    }
}

fn ago(d: chrono::Duration) -> String {
    let s = d.num_seconds().max(0);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", s / 60),
        3600..172_800 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86_400),
    }
}

pub fn init(ctx: &Ctx) -> Result<()> {
    let path = &ctx.config_path;
    if path.symlink_metadata().is_ok() {
        println!("tidy: {} already exists, left as is", ctx.show(path));
        return Ok(());
    }
    write_new(path, DEFAULT_CONFIG)?;
    println!("tidy: wrote {} (mode = \"report\")", ctx.show(path));
    Ok(())
}

fn write_new(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

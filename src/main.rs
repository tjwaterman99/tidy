//! tidy: keeps the top of your home directory, your Downloads folder and your Desktop tidy.

mod commands;
mod config;
mod fsops;
mod journal;
mod plan;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "tidy",
    version,
    about = "Keeps your home directory free of stray files",
    long_about = "Keeps your home directory free of stray files.\n\n\
        Strays at the top of your home directory (anything that is not a dotfile and not in the \
        allowlist) move to ~/Documents/Inbox/<date>/. Items in ~/Downloads older than 14 days \
        and on ~/Desktop older than 7 days move to ~/Documents/Archive/<month>/. tidy never deletes or overwrites, logs every move, \
        and `tidy undo` puts the last run back. It starts in report mode, which changes nothing."
)]
struct Cli {
    /// Config file [default: ~/.config/tidy/config.toml]
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Move strays, old downloads and old Desktop items (or, in report mode, list them)
    Run {
        /// Only report what would move, whatever the config's mode
        #[arg(long)]
        dry_run: bool,
    },
    /// Show the last run, the mode, and anything needing attention
    Status,
    /// Put back what the most recent run moved
    Undo {
        /// The run to undo instead of the most recent one
        #[arg(long, value_name = "ID")]
        run: Option<String>,
        /// Only show what would be restored
        #[arg(long)]
        dry_run: bool,
    },
    /// Write a commented default config file if there is none
    Init,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = config::Ctx::from_env(cli.config).and_then(|ctx| match cli.command {
        Command::Run { dry_run } => commands::run(&ctx, dry_run),
        Command::Status => commands::status(&ctx).map(|()| true),
        Command::Undo { run, dry_run } => commands::undo(&ctx, run, dry_run),
        Command::Init => commands::init(&ctx).map(|()| true),
    });
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("tidy: {e:#}");
            ExitCode::FAILURE
        }
    }
}

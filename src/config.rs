//! The settings in `~/.config/tidy/config.toml`, and where tidy keeps its files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

/// Names at the top of the home directory that are never strays.
pub const DEFAULT_ALLOW: &[&str] = &[
    "Applications",
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
    "Public",
    "Repos",
    "Worktrees",
];

/// What `tidy init` writes. It must parse to the defaults (tested).
pub const DEFAULT_CONFIG: &str = r#"# tidy configuration: https://github.com/tjwaterman99/tidy
#
# "report" logs what tidy would move and changes nothing.
# "move" moves things; `tidy undo` puts the last run back.
mode = "report"

# Names at the top of your home directory that are not strays, added to the
# built-in list: Applications, Desktop, Documents, Downloads, Library, Movies,
# Music, Pictures, Public, Repos, Worktrees. Matching ignores case.
# Dotfiles and dot-folders are always left alone.
allow = []

# Items in Downloads untouched for this many days move to the archive.
downloads_days = 14

# Items on the Desktop (eg screenshots) untouched for this many days move to
# the archive.
desktop_days = 7

# Where things go. "~" is your home directory.
# Strays go to <inbox>/<YYYY-MM-DD>/, old downloads and old Desktop items to
# <archive>/<YYYY-MM>/.
inbox = "~/Documents/Inbox"
archive = "~/Documents/Archive"
downloads = "~/Downloads"
desktop = "~/Desktop"
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Report,
    Move,
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Mode::Report => "report",
            Mode::Move => "move",
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    mode: Option<Mode>,
    allow: Option<Vec<String>>,
    downloads_days: Option<u64>,
    desktop_days: Option<u64>,
    inbox: Option<String>,
    archive: Option<String>,
    downloads: Option<String>,
    desktop: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub mode: Mode,
    /// The built-in names plus the ones from the file.
    pub allow: Vec<String>,
    pub downloads_days: u64,
    pub desktop_days: u64,
    pub inbox: PathBuf,
    pub archive: PathBuf,
    pub downloads: PathBuf,
    pub desktop: PathBuf,
    /// The file the settings came from; `None` when it does not exist.
    pub source: Option<PathBuf>,
}

impl Config {
    pub fn load(ctx: &Ctx) -> Result<Config> {
        let path = &ctx.config_path;
        if !path.exists() {
            return Config::from_raw(RawConfig::default(), &ctx.home, None);
        }
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Config::parse(&text, &ctx.home, Some(path.clone()))
    }

    pub fn parse(text: &str, home: &Path, source: Option<PathBuf>) -> Result<Config> {
        let what = source
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "config".into());
        let raw: RawConfig = toml::from_str(text).with_context(|| format!("parsing {what}"))?;
        Config::from_raw(raw, home, source)
    }

    fn from_raw(raw: RawConfig, home: &Path, source: Option<PathBuf>) -> Result<Config> {
        let mut allow: Vec<String> = DEFAULT_ALLOW.iter().map(|s| s.to_string()).collect();
        for name in raw.allow.unwrap_or_default() {
            if name.contains('/') || name.is_empty() {
                bail!("allow: {name:?} must be a single name at the top of your home directory");
            }
            allow.push(name);
        }
        Ok(Config {
            mode: raw.mode.unwrap_or(Mode::Report),
            allow,
            downloads_days: raw.downloads_days.unwrap_or(14),
            desktop_days: raw.desktop_days.unwrap_or(7),
            inbox: expand(raw.inbox.as_deref().unwrap_or("~/Documents/Inbox"), home)?,
            archive: expand(
                raw.archive.as_deref().unwrap_or("~/Documents/Archive"),
                home,
            )?,
            downloads: expand(raw.downloads.as_deref().unwrap_or("~/Downloads"), home)?,
            desktop: expand(raw.desktop.as_deref().unwrap_or("~/Desktop"), home)?,
            source,
        })
    }
}

/// Expands a leading `~`; anything else must be absolute.
fn expand(value: &str, home: &Path) -> Result<PathBuf> {
    let path = if value == "~" {
        home.to_path_buf()
    } else if let Some(rest) = value.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(value)
    };
    if !path.is_absolute() {
        bail!("{value:?} must be absolute or start with ~/");
    }
    Ok(path)
}

/// Where tidy is running: the home directory, its files, and the time.
#[derive(Debug, Clone)]
pub struct Ctx {
    pub home: PathBuf,
    pub config_path: PathBuf,
    pub state_dir: PathBuf,
    pub now: DateTime<Local>,
}

impl Ctx {
    /// `HOME` locates everything. `TIDY_STATE_DIR` moves the logs, and `TIDY_NOW`
    /// (RFC 3339) fixes the clock; both exist for tests and rehearsals.
    pub fn from_env(config: Option<PathBuf>) -> Result<Ctx> {
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .context("HOME is not set")?;
        let config_path = config.unwrap_or_else(|| home.join(".config/tidy/config.toml"));
        let state_dir = std::env::var_os("TIDY_STATE_DIR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/state/tidy"));
        let now = match std::env::var("TIDY_NOW") {
            Ok(s) if !s.is_empty() => DateTime::parse_from_rfc3339(&s)
                .with_context(|| format!("TIDY_NOW={s:?} is not an RFC 3339 time"))?
                .with_timezone(&Local),
            _ => Local::now(),
        };
        Ok(Ctx {
            home,
            config_path,
            state_dir,
            now,
        })
    }

    pub fn moves_log(&self) -> PathBuf {
        self.state_dir.join("moves.jsonl")
    }

    pub fn runs_log(&self) -> PathBuf {
        self.state_dir.join("runs.jsonl")
    }

    /// `path` with the home directory shown as `~`.
    pub fn show(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_parses_to_the_defaults() {
        let home = Path::new("/Users/me");
        let parsed = Config::parse(DEFAULT_CONFIG, home, None).unwrap();
        let defaults = Config::from_raw(RawConfig::default(), home, None).unwrap();
        assert_eq!(parsed, defaults);
        assert_eq!(parsed.mode, Mode::Report);
        assert_eq!(parsed.inbox, home.join("Documents/Inbox"));
        assert_eq!(parsed.downloads_days, 14);
        assert_eq!(parsed.desktop_days, 7);
        assert_eq!(parsed.desktop, home.join("Desktop"));
    }

    #[test]
    fn additions_extend_the_allowlist() {
        let c =
            Config::parse("allow = [\"Code\"]\nmode = \"move\"", Path::new("/h"), None).unwrap();
        assert!(c.allow.iter().any(|a| a == "Code"));
        assert!(c.allow.iter().any(|a| a == "Documents"));
        assert_eq!(c.mode, Mode::Move);
    }

    #[test]
    fn rejects_typos_and_relative_paths() {
        assert!(Config::parse("mdoe = \"move\"", Path::new("/h"), None).is_err());
        assert!(Config::parse("mode = \"delete\"", Path::new("/h"), None).is_err());
        assert!(Config::parse("inbox = \"Inbox\"", Path::new("/h"), None).is_err());
        assert!(Config::parse("allow = [\"a/b\"]", Path::new("/h"), None).is_err());
    }
}

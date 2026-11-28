//! Moving one thing without ever replacing another.

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Renames `from` to `to`, failing with `AlreadyExists` if `to` exists. The
/// check and the rename are one system call where the platform offers it.
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let c_from = CString::new(from.as_os_str().as_bytes())?;
    let c_to = CString::new(to.as_os_str().as_bytes())?;
    #[cfg(target_os = "macos")]
    let rc = unsafe { libc::renamex_np(c_from.as_ptr(), c_to.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            c_from.as_ptr(),
            libc::AT_FDCWD,
            c_to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let rc = {
        if to.symlink_metadata().is_ok() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        unsafe { libc::rename(c_from.as_ptr(), c_to.as_ptr()) }
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `name` with ` (n)` before its extension: `notes (2).txt`, `a (3).tar.gz`, `dir (2)`.
pub fn numbered(name: &str, n: u32) -> String {
    if n <= 1 {
        return name.to_string();
    }
    let lower = name.to_ascii_lowercase();
    let split = [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"]
        .iter()
        .find(|ext| lower.ends_with(*ext) && lower.len() > ext.len())
        .map(|ext| name.len() - ext.len())
        .or_else(|| name.rfind('.').filter(|&i| i > 0));
    match split {
        Some(i) => format!("{} ({n}){}", &name[..i], &name[i..]),
        None => format!("{name} ({n})"),
    }
}

/// Moves `from` into `dir` as `name`, or `name (2)`, `name (3)`... if taken.
/// Creates `dir`. Returns where it landed. A symlink is moved, not followed.
pub fn move_unique(from: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    for n in 1..10_000 {
        let to = dir.join(numbered(name, n));
        match rename_noreplace(from, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            // Some file systems report a taken name as "directory not empty".
            Err(e) if e.raw_os_error() == Some(libc::ENOTEMPTY) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(format!(
        "no free name for {name} in {}",
        dir.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbering_keeps_the_extension() {
        assert_eq!(numbered("notes.txt", 1), "notes.txt");
        assert_eq!(numbered("notes.txt", 2), "notes (2).txt");
        assert_eq!(numbered("backup.tar.gz", 3), "backup (3).tar.gz");
        assert_eq!(numbered("folder", 2), "folder (2)");
        assert_eq!(numbered(".env", 2), ".env (2)");
        assert_eq!(numbered("My.App.app", 2), "My.App (2).app");
    }

    #[test]
    fn never_replaces_an_existing_file() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("a.txt");
        let dir = t.path().join("dest");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "old").unwrap();
        std::fs::write(&src, "new").unwrap();
        assert_eq!(
            rename_noreplace(&src, &dir.join("a.txt"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        let to = move_unique(&src, &dir, "a.txt").unwrap();
        assert_eq!(to, dir.join("a (2).txt"));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(to).unwrap(), "new");
    }

    #[test]
    fn moves_a_symlink_not_its_target() {
        let t = tempfile::tempdir().unwrap();
        let target = t.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, t.path().join("link")).unwrap();
        let to = move_unique(&t.path().join("link"), &t.path().join("d"), "link").unwrap();
        assert!(to.symlink_metadata().unwrap().file_type().is_symlink());
        assert!(target.is_dir());
    }
}

//! Restricted local POSIX (macOS / Linux / Android) backend for `qi_app_runner`.
//!
//! Uses `O_NOFOLLOW`, `O_DIRECTORY`, `fstat` `(dev, ino)` identity binding,
//! exclusive temporary creation (`O_CREAT | O_EXCL`), and atomic no-replace
//! publication via `hard_link` + parent directory `fsync` + temporary unlink.
//! No external crate and no `unsafe` code are required.

use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(any(target_os = "macos", target_os = "ios"))]
const O_DIRECTORY: i32 = 0x10_0000;
#[cfg(any(target_os = "freebsd", target_os = "netbsd", target_os = "openbsd"))]
const O_DIRECTORY: i32 = 0x2_0000;

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "aarch64", target_arch = "arm")
))]
const O_DIRECTORY: i32 = 0o040_000;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "aarch64", target_arch = "arm")
))]
const O_NOFOLLOW: i32 = 0o100_000;

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(any(target_arch = "aarch64", target_arch = "arm"))
))]
const O_DIRECTORY: i32 = 0o200_000;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(any(target_arch = "aarch64", target_arch = "arm"))
))]
const O_NOFOLLOW: i32 = 0o400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identity {
    pub dev: u64,
    pub ino: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub identity: Identity,
    pub size: u64,
    pub mtime: i64,
    pub mtime_nsec: i64,
    pub is_dir: bool,
    pub is_file: bool,
    pub is_symlink: bool,
}

pub(crate) fn directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW)
        .open(path)
}

pub(crate) fn read(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
}

pub(crate) fn inspect(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
}

pub(crate) fn temporary(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(path)
}

pub(crate) fn snapshot(file: &File) -> io::Result<Snapshot> {
    let meta = file.metadata()?;
    let ft = meta.file_type();
    Ok(Snapshot {
        identity: Identity {
            dev: meta.dev(),
            ino: meta.ino(),
        },
        size: meta.size(),
        mtime: meta.mtime(),
        mtime_nsec: meta.mtime_nsec(),
        is_dir: ft.is_dir(),
        is_file: ft.is_file(),
        is_symlink: ft.is_symlink(),
    })
}

pub(crate) fn final_path(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}

/// Atomically publishes an owned temporary file without replacing any existing
/// destination entry. POSIX `link` fails with `EEXIST` if `destination` exists.
pub(crate) fn publish(
    parent_dir: &File,
    temporary_path: &Path,
    expected_identity: Identity,
    destination: &Path,
) -> io::Result<()> {
    let meta = fs::symlink_metadata(temporary_path)?;
    if meta.dev() != expected_identity.dev || meta.ino() != expected_identity.ino {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "temporary file identity changed before publish",
        ));
    }
    fs::hard_link(temporary_path, destination)?;
    // Sync parent directory so the new link is durable, then best-effort remove
    // the temporary staging name.
    let _ = parent_dir.sync_all();
    let _ = fs::remove_file(temporary_path);
    Ok(())
}

/// Removes the staging temporary file only if its `(dev, ino)` still matches
/// the owned handle created by this session.
pub(crate) fn discard(temporary_path: &Path, expected_identity: Identity) -> io::Result<()> {
    let meta = match fs::symlink_metadata(temporary_path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if meta.dev() != expected_identity.dev || meta.ino() != expected_identity.ino {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "temporary file identity changed before cleanup",
        ));
    }
    fs::remove_file(temporary_path)
}

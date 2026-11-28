//! Platform-specific open helpers for lock files that must not follow a
//! final-component symlink. Parent components are still checked separately;
//! these helpers close the final-component swap window as far as std/os
//! flags allow.

use std::fs::File;
#[cfg(not(unix))]
use std::fs::OpenOptions;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

#[cfg(unix)]
fn cstring(bytes: &[u8]) -> std::io::Result<std::ffi::CString> {
    std::ffi::CString::new(bytes).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path component contains NUL",
        )
    })
}

/// Resolve ancestor symlinks the caller did not mint (macOS tempdirs
/// route through `/var` → `/private/var`) while leaving the final
/// component untouched: `O_NOFOLLOW` still applies to it at open time.
/// The subsequent descriptor-relative walk then fails closed on any
/// post-resolution ancestor swap rather than redirecting; the residual
/// window is the canonicalize call itself, which is the same exposure a
/// plain `open` has.
#[cfg(unix)]
fn with_resolved_parent(path: &Path) -> std::io::Result<PathBuf> {
    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "confined open requires a final file component",
        )
    })?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(std::fs::canonicalize(parent)?.join(file_name))
}

/// Unix descriptor-relative traversal. Every parent component and the
/// final component are opened with O_NOFOLLOW beneath the already-opened
/// parent descriptor, so replacing `.cv` or `store` with a symlink after
/// lexical validation cannot redirect the final open outside the tree.
#[cfg(unix)]
fn open_confined(path: &Path, flags: libc::c_int, mode: libc::c_int) -> std::io::Result<File> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::FromRawFd;

    let mut components = path.components().peekable();
    let mut fd = match components.peek() {
        Some(std::path::Component::RootDir) => {
            components.next();
            unsafe {
                libc::open(
                    c"/".as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            }
        }
        _ => libc::AT_FDCWD,
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let close_parent = |fd: libc::c_int| {
        if fd != libc::AT_FDCWD {
            unsafe { libc::close(fd) };
        }
    };
    while let Some(component) = components.next() {
        let name = match component {
            std::path::Component::Normal(name) => cstring(name.as_bytes())?,
            std::path::Component::CurDir => continue,
            _ => {
                close_parent(fd);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "confined open rejects non-normal path components",
                ));
            }
        };
        let last = components.peek().is_none();
        let these_flags = if last {
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC
        } else {
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC
        };
        let next = unsafe { libc::openat(fd, name.as_ptr(), these_flags, mode) };
        let err = std::io::Error::last_os_error();
        close_parent(fd);
        if next < 0 {
            return Err(err);
        }
        if last {
            return Ok(unsafe { File::from_raw_fd(next) });
        }
        fd = next;
    }
    close_parent(fd);
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "confined open requires a final file component",
    ))
}

/// Open an existing regular file without following a final-component
/// symlink/reparse point. On Windows the reparse point itself may open; it
/// is never the attacker's target, and callers keep their metadata refusal.
pub(crate) fn open_existing_no_follow(path: &Path, write: bool) -> std::io::Result<File> {
    #[cfg(unix)]
    {
        let flags = if write { libc::O_RDWR } else { libc::O_RDONLY } | libc::O_NOCTTY;
        return open_confined(&with_resolved_parent(path)?, flags, 0);
    }
    #[cfg(windows)]
    {
        let mut options = OpenOptions::new();
        options.read(true);
        if write {
            options.write(true);
        }
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        options.open(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let mut options = OpenOptions::new();
        options.read(true);
        if write {
            options.write(true);
        }
        options.open(path)
    }
}

/// Open a file for read/write, creating it atomically when absent. Existing
/// files are opened with final-component no-follow flags rather than
/// `create(true)`, which would follow a swapped symlink. The boolean is
/// true when this call created the file.
pub(crate) fn open_create_no_follow_status(path: &Path) -> std::io::Result<(File, bool)> {
    #[cfg(unix)]
    let resolved = with_resolved_parent(path)?;
    #[cfg(unix)]
    let path = resolved.as_path();
    for _ in 0..2 {
        #[cfg(unix)]
        let created = open_confined(
            path,
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOCTTY,
            0o666,
        );
        #[cfg(not(unix))]
        let created = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path);
        match created {
            Ok(f) => return Ok((f, true)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                match open_existing_no_follow(path, true) {
                    Ok(f) => return Ok((f, false)),
                    // This implementation never removes lock files; a foreign
                    // removal raced us, so retry as the creator once.
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("lock file {} disappeared while opening", path.display()),
    ))
}

/// Open a file for read/write, creating it atomically when absent. Existing
/// files are opened with final-component no-follow flags rather than
/// `create(true)`, which would follow a swapped symlink.
pub(crate) fn open_create_no_follow(path: &Path) -> std::io::Result<File> {
    open_create_no_follow_status(path).map(|(file, _)| file)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn a_final_component_symlink_present_at_open_is_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim");
        let path = root.path().join("lock");
        std::os::unix::fs::symlink(&victim, &path).unwrap();

        assert!(super::open_create_no_follow(&path).is_err());
        assert!(!victim.exists(), "the symlink target was never created");
        assert!(
            std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
}

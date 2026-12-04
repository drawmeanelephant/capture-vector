//! Shared filesystem mechanics for per-run evidence namespaces.
//!
//! The run *schemas* remain separate: imports and content-audit evidence have
//! different records and failure vocabularies. What is shared here is the
//! smaller filesystem discipline both namespaces require — plain-segment run
//! ids, symlink refusal, a held `run.lock` capability, lock probing, and
//! atomic sibling writes. Keeping those mechanics in one place prevents the
//! safety rules from drifting while preserving independent namespace schemas.

use crate::sidecar::{self, Namespace, SidecarError};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Symlink(PathBuf),
    RunId(String),
    /// A run-id claim lost to an existing file, directory or symlink.
    RunExists(PathBuf),
    /// Locking can only target an existing run directory.
    RunMissing(PathBuf),
    /// The existing run-id path is not a directory.
    NotDirectory(PathBuf),
    /// Another live writer holds this lock.
    LockHeld(PathBuf),
    /// A write was attempted with a lock for another run.
    LockMismatch {
        lock: String,
        record: String,
    },
    /// A report artifact path was outside the run's tool-owned output tree.
    ArtifactOutside(PathBuf),
    /// Raw stderr exceeded the namespace's complete-capture bound.
    StderrTooLarge {
        bytes: u64,
        cap: u64,
    },
    Json(serde_json::Error),
    Schema(SidecarError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Symlink(p) => write!(f, "refusing symlinked {}", p.display()),
            Error::RunId(id) => write!(f, "run id {id:?} must be one plain path segment"),
            Error::RunExists(p) => write!(
                f,
                "run id path {} already exists; this run was not started",
                p.display()
            ),
            Error::RunMissing(p) => write!(f, "run directory {} does not exist", p.display()),
            Error::NotDirectory(p) => write!(f, "run path {} is not a directory", p.display()),
            Error::LockHeld(p) => write!(
                f,
                "lock acquisition failed because the operation would block: {}",
                p.display()
            ),
            Error::LockMismatch { lock, record } => {
                write!(f, "run lock {lock:?} cannot write a record for {record:?}")
            }
            Error::ArtifactOutside(p) => write!(
                f,
                "artifact {} is outside the run's tool-owned out directory",
                p.display()
            ),
            Error::StderrTooLarge { bytes, cap } => write!(
                f,
                "stderr evidence is {bytes} bytes, exceeding the {cap}-byte capture cap"
            ),
            Error::Json(e) => write!(f, "{e}"),
            Error::Schema(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub(crate) fn is_link(p: &Path) -> Result<bool, Error> {
    match std::fs::symlink_metadata(p) {
        Ok(m) => Ok(crate::paths::is_link(&m)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn entry_is_real_dir(entry: &std::fs::DirEntry) -> Result<bool, Error> {
    let meta = std::fs::symlink_metadata(entry.path())?;
    Ok(!crate::paths::is_link(&meta) && meta.is_dir())
}

pub(crate) fn refuse_links(paths: &[&Path]) -> Result<(), Error> {
    for p in paths {
        if is_link(p)? {
            return Err(Error::Symlink(p.to_path_buf()));
        }
    }
    Ok(())
}

fn plain_segment(id: &str) -> bool {
    let mut parts = Path::new(id).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) && !id.contains(['/', '\\'])
}

/// `<root>/<namespace-dir>/<run_id>`.
pub(crate) fn run_dir(root: &Path, namespace_dir: &str, run_id: &str) -> Result<PathBuf, Error> {
    if !plain_segment(run_id) {
        return Err(Error::RunId(run_id.into()));
    }
    Ok(root.join(namespace_dir).join(run_id))
}

/// A held exclusive lock on one run directory's `run.lock`.
///
/// This is a capability, not a cache: the file stays open exactly as long as
/// the operation that claimed or adopted the run. Construction is possible
/// only through the namespace claim/lock functions, and run writes borrow it,
/// so writes outside a held operation are unrepresentable.
///
/// Documented limitation: a same-user process can delete or replace
/// `run.lock` externally while it is held, splitting the capability from the
/// path a later probe observes. That requires deliberate local interference
/// inside `.cv` — and a same-user attacker can already modify or delete the
/// run's artifacts directly — so it is accepted rather than structurally
/// closed for this evidence boundary.
#[derive(Debug)]
pub struct RunLock {
    pub(crate) root: PathBuf,
    pub(crate) run_id: String,
    pub(crate) dir: PathBuf,
    _file: File,
}

impl RunLock {
    pub(crate) fn new(root: PathBuf, run_id: String, dir: PathBuf, file: File) -> Self {
        Self {
            root,
            run_id,
            dir,
            _file: file,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The conventional tool-owned output directory beside app metadata.
    pub fn out(&self) -> PathBuf {
        self.dir.join("out")
    }
}

/// What a lock probe observed without creating anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunProbe {
    /// A live writer holds `run.lock`.
    Held,
    /// `run.lock` exists and can be locked. The probe releases it at once.
    Free,
    /// The run directory or its lock file does not exist.
    Missing,
}

pub(crate) fn lock_exclusive(file: &File, path: &Path) -> Result<(), Error> {
    crate::lock::try_lock_settled(file).map_err(|e| match e {
        TryLockError::WouldBlock => Error::LockHeld(path.to_path_buf()),
        TryLockError::Error(e) => Error::Io(e),
    })
}

pub(crate) fn ensure_schema(root: &Path, schema: &Namespace) -> Result<(), Error> {
    let cv = root.join(".cv");
    let base = root.join(schema.dir);
    refuse_links(&[&cv, &base])?;
    sidecar::ensure(root, schema).map_err(Error::Schema)?;
    // The namespace directory is created by `ensure`; re-check after that
    // write window rather than following a swapped symlink onwards.
    refuse_links(&[&cv, &base])?;
    Ok(())
}

/// Claim a fresh run id beneath `schema.dir`.
///
/// The atomic correctness mechanism is `create_dir`: if two windows choose
/// the same id exactly one creates `<run-id>`, and the loser writes no
/// record. The winner then creates `run.lock` exclusively and locks it for
/// the operation lifetime. Failure after directory creation is fail-closed:
/// the empty claim stays behind rather than letting another writer reuse
/// ambiguous output.
pub(crate) fn claim_run(
    root: &Path,
    schema: &Namespace,
    lock_name: &str,
    run_id: &str,
) -> Result<RunLock, Error> {
    let dir = run_dir(root, schema.dir, run_id)?;
    let cv = root.join(".cv");
    let base = root.join(schema.dir);
    refuse_links(&[&cv, &base, &dir])?;
    ensure_schema(root, schema)?;
    if is_link(&dir)? {
        return Err(Error::Symlink(dir));
    }
    if let Err(e) = std::fs::create_dir(&dir) {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            if is_link(&dir)? {
                return Err(Error::Symlink(dir));
            }
            return Err(Error::RunExists(dir));
        }
        return Err(e.into());
    }
    let lock_path = dir.join(lock_name);
    refuse_links(&[&lock_path])?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&lock_path)?;
    lock_exclusive(&file, &lock_path)?;
    Ok(RunLock::new(root.to_path_buf(), run_id.into(), dir, file))
}

/// Lock an existing run directory. The run directory itself is never created
/// here, and a symlinked lock path is refused rather than followed.
pub(crate) fn lock_run(
    root: &Path,
    namespace_dir: &str,
    lock_name: &str,
    run_id: &str,
) -> Result<RunLock, Error> {
    let dir = run_dir(root, namespace_dir, run_id)?;
    let lock_path = dir.join(lock_name);
    refuse_links(&[
        &root.join(".cv"),
        &root.join(namespace_dir),
        &dir,
        &lock_path,
    ])?;
    let meta = match std::fs::symlink_metadata(&dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::RunMissing(dir));
        }
        Err(e) => return Err(e.into()),
    };
    if !meta.is_dir() {
        return Err(Error::NotDirectory(dir));
    }
    let file = crate::open::open_create_no_follow(&lock_path)?;
    refuse_links(&[&lock_path])?;
    lock_exclusive(&file, &lock_path)?;
    Ok(RunLock::new(root.to_path_buf(), run_id.into(), dir, file))
}

/// Observe a run lock without creating or modifying anything.
///
/// A successful `Free` probe is released before returning. Lock-open or
/// lock-read errors are errors rather than a fail-open "free" answer, so a
/// caller that needs the lock must refuse the operation.
pub(crate) fn probe_run(
    root: &Path,
    namespace_dir: &str,
    lock_name: &str,
    run_id: &str,
) -> Result<RunProbe, Error> {
    let dir = run_dir(root, namespace_dir, run_id)?;
    let lock_path = dir.join(lock_name);
    refuse_links(&[
        &root.join(".cv"),
        &root.join(namespace_dir),
        &dir,
        &lock_path,
    ])?;
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if crate::paths::is_link(&m) => return Err(Error::Symlink(dir)),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(RunProbe::Missing),
        Err(e) => return Err(e.into()),
    }
    match std::fs::symlink_metadata(&lock_path) {
        Ok(m) if crate::paths::is_link(&m) => return Err(Error::Symlink(lock_path)),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(RunProbe::Missing),
        Err(e) => return Err(e.into()),
    }
    // Windows lock acquisition may require a write-capable handle. The open
    // is non-creating, non-truncating, and final-component no-follow on every
    // platform; mutation is impossible because the probe only lock-tests and
    // closes the handle.
    let file = match crate::open::open_existing_no_follow(&lock_path, cfg!(windows)) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(RunProbe::Missing),
        Err(e) => return Err(e.into()),
    };
    match file.try_lock() {
        Ok(()) => Ok(RunProbe::Free),
        Err(TryLockError::WouldBlock) => Ok(RunProbe::Held),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_tmp(dir: &Path, target: &str) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".{target}.tmp-{}-{n}", std::process::id()))
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<(), Error> {
    File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> Result<(), Error> {
    // Windows directory fsync is not represented by opening the directory as
    // a std File. Atomic rename still gives process-crash atomicity there;
    // power-loss durability is platform-dependent and not claimed.
    Ok(())
}

/// Write bytes through a unique temporary sibling, fsync the file, then
/// rename. This is process-crash atomic; on Unix the directory is fsynced
/// too. Each temporary name is unique and created exclusively; only a temp
/// file created by this call is removed after a failed write, while fixed
/// foreign `*.tmp` entries are never deletion or truncation vectors.
pub(crate) fn write_atomic_in_run(dir: &Path, target: &str, bytes: &[u8]) -> Result<(), Error> {
    let path = dir.join(target);
    refuse_links(&[&path])?;
    for _ in 0..100 {
        let tmp = unique_tmp(dir, target);
        let mut f = match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        let written = std::io::Write::write_all(&mut f, bytes).and_then(|()| f.sync_all());
        drop(f);
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        if let Err(e) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        sync_dir(dir)?;
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("could not allocate a unique temporary name for {target}"),
    )
    .into())
}

/// Write raw process stderr bytes inside the locked run and return metadata.
pub(crate) fn write_stderr(
    lock: &RunLock,
    schema: &Namespace,
    stderr_name: &str,
    bytes: &[u8],
    digest: impl FnOnce(&[u8]) -> String,
) -> Result<(u64, String), Error> {
    refuse_links(&[
        &lock.root.join(".cv"),
        &lock.root.join(schema.dir),
        &lock.dir,
        &lock.dir.join(stderr_name),
    ])?;
    sidecar::ensure(&lock.root, schema).map_err(Error::Schema)?;
    write_atomic_in_run(&lock.dir, stderr_name, bytes)?;
    Ok((bytes.len() as u64, digest(bytes)))
}

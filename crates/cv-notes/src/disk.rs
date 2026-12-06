//! `.cv/research/` on disk: `notes.jsonl` + `provenance.jsonl` are truth
//! (append-only, fsync'd, torn tail dropped on open). `index.sqlite` is a
//! FTS5 index in OS app-data (never under `.cv/` — sync folders corrupt
//! SQLite journal artifacts), rebuilt whenever it is missing, corrupt
//! or stale.
//! One writer lock covers both journals and the index.

use crate::model::{Capture, CaptureStorage};
use crate::notebook::Notebook;
use crate::port::ResearchPort;
use crate::record::{Provenance, Record};
use crate::session::Research;
use cv_core::engine::{Engine, PageDraft, WriteOutcome};
use cv_core::id::{AccountId, StableId};
use cv_core::sys::{Clock, Timestamp};
use cv_store::sidecar::{self, Namespace, SidecarError};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const DIR: &str = ".cv/research";
pub const NOTES: &str = "notes.jsonl";
pub const PROVENANCE: &str = "provenance.jsonl";
pub const INDEX: &str = "index.sqlite";
pub const WRITER_LOCK: &str = ".cv/research.writer.lock";
pub const ATTACHMENTS: &str = ".cv/research/attachments";
const MAX_CAPTURE_COPY_BYTES: u64 = 64 * 1024 * 1024;
const INDEX_SCHEMA: i64 = 1;
const INDEX_DDL: &str = "CREATE TABLE IF NOT EXISTS cv_index_meta(
     namespace TEXT PRIMARY KEY, schema INTEGER NOT NULL, journal_lines INTEGER NOT NULL);
 CREATE VIRTUAL TABLE IF NOT EXISTS research_notes_fts
     USING fts5(note UNINDEXED, title, body, tags);";

/// `.cv/research/` sidecar schema. v1 = `notes.jsonl` + `provenance.jsonl`
/// as [`Record`]/[`Provenance`] lines; v0 is the same shape, unstamped.
pub const SIDECAR: Namespace = Namespace {
    name: "research",
    dir: DIR,
    current: 1,
    migrations: &[sidecar::ADOPT_UNSTAMPED],
};

#[derive(Debug, thiserror::Error)]
pub enum DiskError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("schema: {0}")]
    Schema(#[from] SidecarError),
    #[error("research silo already open (writer lock at {0:?})")]
    Locked(PathBuf),
}

/// Append-only JSONL file.
struct Jsonl {
    file: File,
    lines: u64,
}

/// What a journal scan found on open.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Scan {
    pub lines: u64,
    /// Bytes of an unterminated final line that were truncated away.
    pub torn_bytes: u64,
    /// Complete lines that failed to decode (kept on disk, skipped).
    pub undecodable: u64,
}

impl Jsonl {
    fn open<T: DeserializeOwned>(path: &Path) -> Result<(Self, Vec<T>, Scan), DiskError> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)?;
        let good = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let mut scan = Scan {
            torn_bytes: (buf.len() - good) as u64,
            ..Scan::default()
        };
        if scan.torn_bytes > 0 {
            // Append-only handles can't truncate on Windows.
            let w = OpenOptions::new().write(true).open(path)?;
            w.set_len(good as u64)?;
            w.sync_all()?;
        }
        let mut out = Vec::new();
        for line in buf[..good].split(|b| *b == b'\n') {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            scan.lines += 1;
            match serde_json::from_slice(line) {
                Ok(v) => out.push(v),
                Err(_) => scan.undecodable += 1,
            }
        }
        Ok((
            Self {
                file,
                lines: scan.lines,
            },
            out,
            scan,
        ))
    }

    fn append<T: Serialize>(&mut self, v: &T) -> Result<(), DiskError> {
        let mut line = serde_json::to_vec(v)?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        self.file.sync_data()?;
        self.lines += 1;
        Ok(())
    }

    fn lines(&self) -> u64 {
        self.lines
    }
}

/// Whitespace/case-normalized DDL for contract comparison: producers
/// cannot hide foreign options in formatting differences.
fn normalize_ddl(sql: &str) -> String {
    sql.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Rebuildable FTS5 projection of the notes journal. A rebuild installs
/// a brand-new file by rename, so the writer lock owner must close its
/// handle before rebuilding and re-open it after — exactly what
/// `open_inner` sequences. No long-lived second owner may exist: the
/// writer lock is exclusive to one process and one open session.
pub struct FtsIndex {
    conn: Connection,
}

impl FtsIndex {
    fn open(path: &Path) -> Result<Self, DiskError> {
        let conn = cv_store::sqlite_projection::connect_with_ddl(path, INDEX_DDL)?;
        Ok(Self { conn })
    }

    /// Column names of `table` in order; empty when the table is absent.
    fn table_columns(conn: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
        let mut st = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let cols = st
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(cols)
    }

    /// Whether the opened database is exactly the owned projection shape:
    /// the meta and FTS5 virtual tables with their expected columns, the
    /// FTS5 shadow tables, and nothing else. Foreign debris or a wrong
    /// shape (an ordinary table shadowing the FTS name, wrong columns)
    /// means the file cannot be trusted however fresh its metadata
    /// counters look.
    fn owned_schema_valid(conn: &Connection) -> rusqlite::Result<bool> {
        const OWNED: &[&str] = &[
            "cv_index_meta",
            "research_notes_fts",
            "research_notes_fts_config",
            "research_notes_fts_content",
            "research_notes_fts_data",
            "research_notes_fts_docsize",
            "research_notes_fts_idx",
        ];
        // Every object must be an owned table: foreign views, triggers
        // or indexes are debris however valid the tables look.
        let mut st = conn.prepare(
            "SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' AND type != 'table'",
        )?;
        if st.exists([])? {
            return Ok(false);
        }
        let mut st = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let mut tables: Vec<String> = st
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        tables.sort();
        let mut owned: Vec<&str> = OWNED.to_vec();
        owned.sort();
        if tables != owned {
            return Ok(false);
        }
        let fts_sql: String = conn.query_row(
            "SELECT sql FROM sqlite_master WHERE name = 'research_notes_fts'",
            [],
            |r| r.get(0),
        )?;
        // The full DDL contract, not just the shape: a foreign tokenizer
        // or content option (`tokenize='porter …'`, external content)
        // changes what search matches while columns and metadata look
        // correct. Compare whitespace/case-normalized text so producers
        // cannot hide options in formatting.
        const EXPECTED_FTS_DDL: &str = "CREATE VIRTUAL TABLE research_notes_fts
             USING fts5(note UNINDEXED, title, body, tags)";
        if normalize_ddl(&fts_sql) != normalize_ddl(EXPECTED_FTS_DDL) {
            return Ok(false);
        }
        Ok(
            Self::table_columns(conn, "cv_index_meta")? == ["namespace", "schema", "journal_lines"]
                && Self::table_columns(conn, "research_notes_fts")?
                    == ["note", "title", "body", "tags"],
        )
    }

    /// Whether the index at `path` cannot stand in for a replay of
    /// `lines` journal lines: missing, unreadable, foreign, wrong-shaped
    /// or stale. The probe connection is always closed before returning,
    /// so the caller may replace the file immediately afterwards (a
    /// rename over it would otherwise trip Windows sharing discipline).
    fn needs_rebuild(path: &Path, lines: u64) -> bool {
        cv_store::sqlite_projection::probe_needs_rebuild(path, INDEX_DDL, |conn| {
            Ok(Self::journal_lines(conn)? != Some(lines) || !Self::owned_schema_valid(conn)?)
        })
    }

    fn journal_lines(conn: &Connection) -> rusqlite::Result<Option<u64>> {
        let mut st =
            conn.prepare("SELECT schema, journal_lines FROM cv_index_meta WHERE namespace = ?1")?;
        let mut rows = st.query(params![crate::NAMESPACE])?;
        Ok(match rows.next()? {
            Some(r) if r.get::<_, i64>(0)? == INDEX_SCHEMA => Some(r.get::<_, i64>(1)? as u64),
            _ => None,
        })
    }

    fn set_lines(conn: &Connection, lines: u64) -> Result<(), DiskError> {
        conn.execute(
            "INSERT INTO cv_index_meta(namespace, schema, journal_lines) VALUES (?1, ?2, ?3)
             ON CONFLICT(namespace) DO UPDATE SET schema = ?2, journal_lines = ?3",
            params![crate::NAMESPACE, INDEX_SCHEMA, lines as i64],
        )?;
        Ok(())
    }

    fn rebuild_connection(
        conn: &mut Connection,
        nb: &Notebook,
        lines: u64,
    ) -> Result<(), DiskError> {
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM research_notes_fts", [])?;
        for n in nb.notes() {
            let tags: Vec<&str> = n.tags.iter().map(String::as_str).collect();
            tx.execute(
                "INSERT INTO research_notes_fts(note, title, body, tags) VALUES (?1, ?2, ?3, ?4)",
                params![n.id.0, n.title, n.body_md, tags.join(" ")],
            )?;
        }
        tx.commit()?;
        Self::set_lines(conn, lines)
    }

    pub fn rebuild(&mut self, nb: &Notebook, lines: u64) -> Result<(), DiskError> {
        Self::rebuild_connection(&mut self.conn, nb, lines)
    }

    /// Build a complete replacement beside `path`, then install it with a
    /// same-directory rename. The old index remains readable until the
    /// replacement is complete.
    fn rebuild_atomic(path: &Path, nb: &Notebook, lines: u64) -> Result<(), DiskError> {
        cv_store::sqlite_projection::replace_with_rebuild(path, INDEX_DDL, |conn| {
            Self::rebuild_connection(conn, nb, lines)
        })
    }

    fn apply(&self, rec: &Record, lines: u64) -> Result<(), DiskError> {
        match rec {
            Record::Captured { note } => {
                self.conn.execute(
                    "INSERT INTO research_notes_fts(note, title, body, tags) VALUES (?1, ?2, ?3, '')",
                    params![note.id.0, note.title, note.body_md],
                )?;
            }
            Record::Edited {
                note,
                title,
                body_md,
                ..
            } => {
                if let Some(t) = title {
                    self.conn.execute(
                        "UPDATE research_notes_fts SET title = ?2 WHERE note = ?1",
                        params![note.0, t],
                    )?;
                }
                if let Some(b) = body_md {
                    self.conn.execute(
                        "UPDATE research_notes_fts SET body = ?2 WHERE note = ?1",
                        params![note.0, b],
                    )?;
                }
            }
            Record::Tagged { note, tag, .. } => {
                self.conn.execute(
                    "UPDATE research_notes_fts SET tags = trim(tags || ' ' || ?2) WHERE note = ?1",
                    params![note.0, tag],
                )?;
            }
            _ => {}
        }
        Self::set_lines(&self.conn, lines)
    }

    /// Every whitespace token becomes a quoted FTS5 phrase, ANDed — user
    /// text never reaches the MATCH grammar unescaped.
    pub fn search(&self, query: &str) -> Result<Vec<StableId>, DiskError> {
        let q: Vec<String> = query
            .split_whitespace()
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let mut st = self.conn.prepare(
            "SELECT note FROM research_notes_fts WHERE research_notes_fts MATCH ?1 ORDER BY rank, note",
        )?;
        let rows = st.query_map(params![q.join(" ")], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).map(StableId).collect())
    }
}

/// What [`open`] recovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenReport {
    pub notes: Scan,
    pub provenance: Scan,
    /// Decoded records the fold rejected (e.g. edits of unknown notes).
    pub rejected: u64,
    pub index_rebuilt: bool,
    pub schema: sidecar::Outcome,
}

pub struct DiskPort {
    root: PathBuf,
    notes: Jsonl,
    provenance: Jsonl,
    index: FtsIndex,
    clock: Box<dyn Clock + Send>,
    writer: Option<Box<dyn Engine>>,
    // Drop after the journals and index. Leave the lock file in place:
    // unlinking it would let an opener lock a different file.
    _writer_lock: WriterLock,
}

impl DiskPort {
    /// Attach the engine whose `write_content` performs promotions.
    pub fn with_writer(mut self, engine: Box<dyn Engine>) -> Self {
        self.writer = Some(engine);
        self
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}

struct WriterLock(File);

impl Drop for WriterLock {
    fn drop(&mut self) {
        // Do not wait for a forked subprocess to close any inherited handle.
        let _ = self.0.unlock();
    }
}

fn lock_writer(root: &Path) -> Result<WriterLock, DiskError> {
    let path = root.join(WRITER_LOCK);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(SidecarError::Escapes {
                namespace: SIDECAR.name,
                path,
            }
            .into());
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    match cv_store::lock::try_lock_settled(&file) {
        Ok(()) => Ok(WriterLock(file)),
        Err(TryLockError::WouldBlock) => Err(DiskError::Locked(path)),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Replay `.cv/research/` under `root` into a session, holding the
/// exclusive writer lock until the disk port is dropped.
pub fn open(
    root: &Path,
    account: AccountId,
    clock: Box<dyn Clock + Send>,
) -> Result<(Research<DiskPort>, OpenReport), DiskError> {
    open_inner(root, account, clock, false)
}

/// Open after forcibly rebuilding the SQLite projection from JSONL. The
/// writer lock is held before either the journals or index are touched.
pub fn open_rebuilding_index(
    root: &Path,
    account: AccountId,
    clock: Box<dyn Clock + Send>,
) -> Result<(Research<DiskPort>, OpenReport), DiskError> {
    open_inner(root, account, clock, true)
}

fn open_inner(
    root: &Path,
    account: AccountId,
    clock: Box<dyn Clock + Send>,
    force_index_rebuild: bool,
) -> Result<(Research<DiskPort>, OpenReport), DiskError> {
    // Stamping uses a separate schema lock and does not touch the journals
    // or index. Reject unsupported schemas before creating the writer lock.
    let schema = sidecar::ensure(root, &SIDECAR)?;
    let writer_lock = lock_writer(root)?;
    let dir = root.join(DIR);
    let (notes, recs, notes_scan) = Jsonl::open::<Record>(&dir.join(NOTES))?;
    let (provenance, provs, prov_scan) = Jsonl::open::<Provenance>(&dir.join(PROVENANCE))?;
    let mut nb = Notebook::new(account);
    let mut report = OpenReport {
        notes: notes_scan,
        provenance: prov_scan,
        rejected: 0,
        index_rebuilt: false,
        schema,
    };
    for r in &recs {
        if nb.apply(r).is_err() {
            report.rejected += 1;
        }
    }
    for p in &provs {
        if nb.apply_provenance(p).is_err() {
            report.rejected += 1;
        }
    }
    let index_dir = cv_store::paths::create_project_index_dir(root, "research")?;
    let index_path = index_dir.join(INDEX);
    // Stale, foreign and corrupt indexes all rebuild through the same
    // complete-replacement protocol as a forced rebuild: replaying into
    // the existing file would keep a foreign shape (an ordinary table
    // shadowing the FTS5 virtual table, debris tables) and any stale
    // sidecar artifacts.
    if force_index_rebuild || FtsIndex::needs_rebuild(&index_path, notes.lines()) {
        FtsIndex::rebuild_atomic(&index_path, &nb, notes.lines())?;
        report.index_rebuilt = true;
    }
    let index = FtsIndex::open(&index_path)?;
    // Drop a pre-app-data index (and its journal artifacts); it
    // rebuilds from the journals.
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.join(format!("{INDEX}{suffix}")));
    }
    let port = DiskPort {
        root: root.to_path_buf(),
        notes,
        provenance,
        index,
        clock,
        writer: None,
        _writer_lock: writer_lock,
    };
    Ok((Research::new(nb, port), report))
}

fn sanitized_file_name(source: &Path) -> String {
    let raw = source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("capture");
    let out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let out = out.trim_matches('.').trim_end_matches(['.', ' ']);
    if out.is_empty() {
        "capture".into()
    } else {
        out.into()
    }
}

fn copy_capture_file(root: &Path, source_text: &str) -> Result<(String, String), String> {
    let input = Path::new(source_text);
    let source = if input.is_absolute() {
        input.to_path_buf()
    } else {
        root.join(input)
    };
    let meta = std::fs::symlink_metadata(&source).map_err(|e| format!("capture source: {e}"))?;
    if cv_store::paths::is_link(&meta) {
        return Err("capture source must be a regular file, not a link".into());
    }
    if !meta.is_file() {
        return Err("capture source must be a regular file".into());
    }
    if meta.len() > MAX_CAPTURE_COPY_BYTES {
        return Err(format!(
            "capture source exceeds the {} MiB confined-copy limit",
            MAX_CAPTURE_COPY_BYTES / (1024 * 1024)
        ));
    }
    let name = sanitized_file_name(&source);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    for attempt in 0..100u32 {
        let leaf = format!("{stamp}-{attempt}-{name}");
        let rel_text = format!("{ATTACHMENTS}/{leaf}");
        let rel = Path::new(&rel_text);
        let target = cv_store::paths::create_confined_parent(root, rel)
            .map_err(|e| format!("confined capture target: {e}"))?;
        if target.exists() {
            continue;
        }
        let staged_text = format!("{rel_text}.staged");
        let staged_rel = Path::new(&staged_text);
        let staged = cv_store::paths::create_confined_parent(root, staged_rel)
            .map_err(|e| format!("staged capture target: {e}"))?;
        let copy = std::fs::copy(&source, &staged);
        if let Err(e) = copy {
            let _ = std::fs::remove_file(&staged);
            return Err(format!("copy capture source: {e}"));
        }
        let confirmed_target = cv_store::paths::confirm_confined_file(root, rel)
            .map_err(|e| format!("confined capture target: {e}"))?;
        let confirmed_staged = cv_store::paths::confirm_confined_file(root, staged_rel)
            .map_err(|e| format!("staged capture target: {e}"))?;
        if let Err(e) = cv_store::paths::replace_file(&confirmed_staged, &confirmed_target) {
            let _ = std::fs::remove_file(&confirmed_staged);
            return Err(format!("install confined capture copy: {e}"));
        }
        return Ok((rel_text, source.display().to_string()));
    }
    Err("could not allocate a unique confined capture name".into())
}

fn copied_capture_target(root: &Path, capture: &Capture) -> Option<PathBuf> {
    let (path, storage) = match capture {
        Capture::File { path, storage, .. } | Capture::Image { path, storage, .. } => {
            (path, *storage)
        }
        _ => return None,
    };
    if storage != CaptureStorage::ConfinedCopy || !path.starts_with(&format!("{ATTACHMENTS}/")) {
        return None;
    }
    cv_store::paths::confined_file(root, Path::new(path)).ok()
}

impl ResearchPort for DiskPort {
    fn now(&self) -> Timestamp {
        self.clock.now()
    }
    fn commit(&mut self, rec: &Record) -> Result<(), String> {
        self.notes.append(rec).map_err(|e| e.to_string())?;
        // The index is derived: a failed update only means the next open
        // sees a stale line count and rebuilds.
        let _ = self.index.apply(rec, self.notes.lines());
        Ok(())
    }
    fn commit_provenance(&mut self, p: &Provenance) -> Result<(), String> {
        self.provenance.append(p).map_err(|e| e.to_string())
    }
    fn write_page(&mut self, draft: &PageDraft) -> Option<Result<WriteOutcome, String>> {
        let w = self.writer.as_ref()?;
        Some(
            w.write_content(draft, draft.base)
                .map_err(|e| e.to_string()),
        )
    }
    fn search(&self, query: &str) -> Option<Vec<StableId>> {
        self.index.search(query).ok()
    }
    fn prepare_file_capture(
        &mut self,
        source: &str,
        storage: CaptureStorage,
        image: bool,
        alt: Option<String>,
    ) -> Result<Capture, String> {
        if storage == CaptureStorage::Reference {
            return Ok(if image {
                Capture::Image {
                    path: source.into(),
                    storage,
                    original_path: None,
                    alt,
                }
            } else {
                Capture::File {
                    path: source.into(),
                    storage,
                    original_path: None,
                }
            });
        }
        let (path, original) = copy_capture_file(&self.root, source)?;
        Ok(if image {
            Capture::Image {
                path,
                storage,
                original_path: Some(original),
                alt,
            }
        } else {
            Capture::File {
                path,
                storage,
                original_path: Some(original),
            }
        })
    }
    fn discard_file_capture(&mut self, capture: &Capture) {
        if let Some(path) = copied_capture_target(&self.root, capture) {
            let _ = std::fs::remove_file(path);
        }
    }
    fn describe(&self) -> String {
        format!("{DIR}/{NOTES} ({} lines)", self.notes.lines())
    }
}

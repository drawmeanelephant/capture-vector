//! `.cv/store/` on disk — the on-disk `cv_core::store::Store` port.
//! `docs.jsonl` is the source of truth (append-only, fsync'd; a torn
//! tail is truncated on open, undecodable or other-schema lines are
//! counted and skipped). `index.sqlite` in OS app-data (keyed by the
//! canonical project root, never under `.cv/`) is a rebuildable index.
//!
//! The store is a channel-sink actor: callers enqueue work and receive
//! exactly one completion. They never rendezvous-wait for journal,
//! fsync, SQLite, scan, or rebuild work. `DiskStore::open` is the one
//! blocking constructor; the composition root calls it on a workspace
//! worker, never in a rune frame.
//!
//! Predicate evaluation never reaches SQL: `query` scans the index's
//! JSON column and delegates each document to `Predicate::matches_json`.
//! Boris IR is never persisted.

use crate::sidecar::{self, ADOPT_UNSTAMPED, SidecarError};
use cv_core::id::StableId;
use cv_core::store::{Namespace, Predicate, Reply, Store, Value};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, Weak};

pub const DIR: &str = ".cv/store";
pub const DOCS: &str = "docs.jsonl";
pub const WRITER_LOCK: &str = "writer.lock";
pub const WRITER_LOCK_REL: &str = ".cv/store/writer.lock";
pub const INDEX: &str = "index.sqlite";
const RECORD_SCHEMA: u32 = 1;
const INDEX_SCHEMA: &str = "2";

/// `.cv/store/` sidecar schema. v1 = `docs.jsonl` of [`Record`] lines;
/// v0 is the same shape, unstamped.
pub const SCHEMA: sidecar::Namespace = sidecar::Namespace {
    name: "store",
    dir: DIR,
    current: RECORD_SCHEMA,
    migrations: &[ADOPT_UNSTAMPED],
};

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    schema_version: u32,
    ns: String,
    key: String,
    doc: Value,
}

/// What the journal scan found on open.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Scan {
    pub lines: u64,
    pub undecodable: u64,
    /// Decodable lines written under another `schema_version`.
    pub unsupported: u64,
    /// Bytes of an unterminated final line that were truncated away.
    pub torn_bytes: u64,
}

/// What [`DiskStore::open`] recovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub scan: Scan,
    /// The index was (re)built from the journal this open.
    pub index_rebuilt: bool,
    pub schema: sidecar::Outcome,
    /// This open created `docs.jsonl`.
    pub journal_created: bool,
    /// This open created `docs.jsonl` and flushed its containing directory
    /// entries (Unix evidence only; Windows has no directory handle to flush).
    pub journal_dir_synced: bool,
}

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Sql(rusqlite::Error),
    Json(serde_json::Error),
    Schema(SidecarError),
    /// `.cv/store` state is a symlink to somewhere else.
    Symlink(PathBuf),
    /// Another writer holds the stable store lock.
    Locked(PathBuf),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Sql(e) => write!(f, "{e}"),
            Error::Json(e) => write!(f, "{e}"),
            Error::Schema(e) => write!(f, "{e}"),
            Error::Symlink(p) => write!(f, "refusing symlinked {}", p.display()),
            Error::Locked(p) => write!(
                f,
                "lock acquisition failed because the operation would block: {}",
                p.display()
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sql(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}
impl From<SidecarError> for Error {
    fn from(e: SidecarError) -> Self {
        Error::Schema(e)
    }
}

fn refuse_symlink(p: &Path) -> Result<(), Error> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if crate::paths::is_link(&m) => Err(Error::Symlink(p.to_path_buf())),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn store_err(e: impl std::fmt::Display) -> cv_core::Error {
    cv_core::Error::Store(e.to_string())
}

/// OS app-data path for this project's rebuildable index (keyed by the
/// canonical root, never inside `.cv/`).
pub fn index_path(root: &Path) -> std::io::Result<PathBuf> {
    Ok(crate::paths::project_index_dir(root, "store")?.join(INDEX))
}

struct JournalScan {
    scan: Scan,
    committed_len: u64,
    hash: Sha256,
}

/// Decode the committed journal prefix one line at a time. Unlike the
/// original read-all scan, peak memory is one journal line plus the
/// caller's chosen projection; valid records are reported in append order.
fn scan_journal_file(file: &mut File, mut valid: impl FnMut(Record)) -> Result<JournalScan, Error> {
    file.seek(SeekFrom::Start(0))?;
    let mut scan = Scan::default();
    let mut committed_len = 0u64;
    let mut hash = Sha256::new();
    {
        let mut reader = BufReader::new(&mut *file);
        loop {
            let mut line = Vec::new();
            let n = reader.read_until(b'\n', &mut line)? as u64;
            if n == 0 {
                break;
            }
            if !line.ends_with(b"\n") {
                scan.torn_bytes += n;
                break;
            }
            committed_len += n;
            hash.update(&line);
            let content = &line[..line.len() - 1];
            if content.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            scan.lines += 1;
            match serde_json::from_slice::<Record>(content) {
                Ok(r) if r.schema_version == RECORD_SCHEMA => valid(r),
                Ok(_) => scan.unsupported += 1,
                Err(_) => scan.undecodable += 1,
            }
        }
    }
    file.seek(SeekFrom::End(0))?;
    Ok(JournalScan {
        scan,
        committed_len,
        hash,
    })
}

/// Open the journal and count/decode its committed prefix. A torn final
/// line is crash evidence: it is truncated before any new append.
fn read_journal(path: &Path) -> Result<(File, JournalScan, bool), Error> {
    let (mut file, created) = crate::open::open_create_no_follow_status(path)?;
    let scan = scan_journal_file(&mut file, |_| {})?;
    if scan.scan.torn_bytes > 0 {
        file.set_len(scan.committed_len)?;
        file.sync_all()?;
        file.seek(SeekFrom::End(0))?;
    }
    Ok((file, scan, created))
}

fn hash_hex(hash: &Sha256) -> String {
    let digest = hash.clone().finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Make a freshly created journal's directory entries durable (Unix;
/// Windows has no directory handle to flush).
fn sync_dirs(project_root: &Path, path: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        let mut dir = path.parent();
        while let Some(d) = dir {
            File::open(d)?.sync_all()?;
            if d == project_root {
                break;
            }
            dir = d.parent();
        }
    }
    #[cfg(not(unix))]
    let _ = (project_root, path);
    Ok(())
}

const INDEX_DDL: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS docs (
  ns TEXT NOT NULL, key TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY (ns, key));
";

fn connect_index(path: &Path) -> Result<Connection, Error> {
    let conn = Connection::open(path)?;
    conn.execute_batch(INDEX_DDL)?;
    Ok(conn)
}

/// Whitespace/case-normalized DDL for contract comparison.
fn normalize_ddl(sql: &str) -> String {
    sql.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

#[derive(Debug, PartialEq, Eq)]
struct Column {
    name: String,
    ty: String,
    not_null: bool,
    pk: u8,
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<Column>, Error> {
    let mut st = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = st
        .query_map([], |r| {
            Ok(Column {
                name: r.get(1)?,
                ty: r.get::<_, String>(2)?.to_ascii_uppercase(),
                not_null: r.get::<_, i64>(3)? != 0,
                pk: r.get::<_, i64>(5)? as u8,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

fn col(name: &str, ty: &str, not_null: bool, pk: u8) -> Column {
    Column {
        name: name.into(),
        ty: ty.into(),
        not_null,
        pk,
    }
}

/// Whether the opened database is exactly the owned projection. Column
/// names alone are not evidence: types, nullability, primary-key order,
/// the table set, foreign objects, and canonical DDL all have to match.
fn owned_schema_valid(conn: &Connection) -> Result<bool, Error> {
    let mut st = conn.prepare(
        "SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' AND type != 'table'",
    )?;
    if st.exists([])? {
        return Ok(false);
    }
    let mut st = conn.prepare(
        "SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )?;
    let mut tables: Vec<(String, String)> = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    tables.sort();
    if tables.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>() != ["docs", "meta"] {
        return Ok(false);
    }
    let ddl = |name: &str| {
        tables
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, sql)| normalize_ddl(sql))
            .unwrap_or_default()
    };
    let meta_ddl = "create table meta (k text primary key, v text not null)";
    let docs_ddl = "create table docs ( ns text not null, key text not null, json text not null, primary key (ns, key))";
    if ddl("meta") != meta_ddl || ddl("docs") != docs_ddl {
        return Ok(false);
    }
    Ok(
        table_columns(conn, "meta")? == [col("k", "TEXT", false, 1), col("v", "TEXT", true, 0)]
            && table_columns(conn, "docs")?
                == [
                    col("ns", "TEXT", true, 1),
                    col("key", "TEXT", true, 2),
                    col("json", "TEXT", true, 0),
                ],
    )
}

fn meta_value(conn: &Connection, k: &str) -> Result<Option<String>, Error> {
    Ok(conn
        .query_row("SELECT v FROM meta WHERE k = ?1", params![k], |r| {
            r.get::<_, String>(0)
        })
        .optional()?)
}

/// Whether the index at `path` cannot stand in for a replay of this exact
/// journal. The probe connection is always closed before returning.
fn needs_rebuild(path: &Path, lines: u64, journal_hash: &str) -> bool {
    if !path.is_file() {
        return true;
    }
    (|| -> Result<bool, Error> {
        let conn = connect_index(path)?;
        let lines = lines.to_string();
        let stale = meta_value(&conn, "index_schema")?.as_deref() != Some(INDEX_SCHEMA)
            || meta_value(&conn, "journal_len")?.as_deref() != Some(lines.as_str())
            || meta_value(&conn, "journal_hash")?.as_deref() != Some(journal_hash)
            || !owned_schema_valid(&conn)?;
        conn.close().map_err(|(_, e)| Error::Sql(e))?;
        Ok(stale)
    })()
    .unwrap_or(true)
}

/// Build a complete replacement index beside `path`, streaming the
/// journal rather than materializing every record, then install it with
/// a same-directory rename.
fn rebuild_index_from_journal(
    journal: &mut File,
    path: &Path,
    lines: u64,
    journal_hash: &str,
) -> Result<(), Error> {
    let dir = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "index path has no parent")
    })?;
    let tmp = tempfile::Builder::new()
        .prefix("index-rebuild-")
        .suffix(".sqlite")
        .tempfile_in(dir)?;
    let tmp = tmp.into_temp_path();
    let tmp_path: &Path = tmp.as_ref();
    let result = (|| {
        let mut conn = connect_index(tmp_path)?;
        {
            let tx = conn.transaction()?;
            let mut insert =
                tx.prepare("INSERT OR REPLACE INTO docs (ns, key, json) VALUES (?1, ?2, ?3)")?;
            scan_journal_file(journal, |r| {
                if let Ok(json) = serde_json::to_string(&r.doc) {
                    let _ = insert.execute(params![r.ns, r.key, json]);
                }
            })?;
            drop(insert);
            tx.execute(
                "INSERT INTO meta (k, v) VALUES
                 ('index_schema', ?1), ('journal_len', ?2), ('journal_hash', ?3)",
                params![INDEX_SCHEMA, lines.to_string(), journal_hash],
            )?;
            tx.commit()?;
        }
        conn.close().map_err(|(_, e)| Error::Sql(e))?;
        crate::paths::remove_sqlite_sidecars(path)?;
        crate::paths::replace_file(tmp_path, path)?;
        crate::paths::remove_sqlite_sidecars(path)?;
        Ok(())
    })();
    let _ = crate::paths::remove_sqlite_sidecars(tmp_path);
    result
}

struct Inner {
    journal: File,
    index_path: PathBuf,
    index: Option<Connection>,
    lines: u64,
    committed_len: u64,
    journal_hash: Sha256,
    /// Held until the store drops; the lock file stays on disk.
    _writer_lock: File,
    /// Per-store injected-fault counters (writes, fsyncs, torn mid-writes)
    /// — scoped to this actor so parallel tests never share them.
    #[cfg(test)]
    write_fails: u32,
    #[cfg(test)]
    sync_fails: u32,
    #[cfg(test)]
    partial_fails: u32,
    #[cfg(test)]
    panic_fails: u32,
}

fn close_index(conn: Connection) {
    match conn.close() {
        Ok(()) => {}
        Err((conn, _)) => drop(conn),
    }
}

fn index_put(
    conn: &mut Connection,
    ns: &Namespace,
    key: &StableId,
    doc: &Value,
    lines: u64,
    journal_hash: &str,
) -> Result<(), Error> {
    let json = serde_json::to_string(doc)?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO docs (ns, key, json) VALUES (?1, ?2, ?3)",
        params![ns.0, key.0, json],
    )?;
    tx.execute(
        "INSERT INTO meta (k, v) VALUES ('journal_len', ?1), ('journal_hash', ?2)
         ON CONFLICT(k) DO UPDATE SET v = excluded.v",
        params![lines.to_string(), journal_hash],
    )?;
    tx.commit()?;
    Ok(())
}

fn rebuild_inner_index(inner: &mut Inner) -> Result<(), Error> {
    if let Some(conn) = inner.index.take() {
        close_index(conn);
    }
    let hash = hash_hex(&inner.journal_hash);
    rebuild_index_from_journal(&mut inner.journal, &inner.index_path, inner.lines, &hash)?;
    inner.index = Some(connect_index(&inner.index_path)?);
    Ok(())
}

fn journal_write_all(inner: &mut Inner, line: &[u8]) -> std::io::Result<()> {
    #[cfg(test)]
    {
        if inner.write_fails > 0 {
            inner.write_fails -= 1;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "injected journal write failure",
            ));
        }
        if inner.partial_fails > 0 {
            inner.partial_fails -= 1;
            // A torn mid-write tail: some bytes landed, the call failed.
            inner.journal.write_all(&line[..line.len() / 2])?;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "injected partial journal write",
            ));
        }
    }
    inner.journal.write_all(line)
}

fn journal_sync_data(inner: &mut Inner) -> std::io::Result<()> {
    #[cfg(test)]
    if inner.sync_fails > 0 {
        inner.sync_fails -= 1;
        return Err(std::io::Error::other("injected journal fsync failure"));
    }
    inner.journal.sync_data()
}

/// Whether the exact complete line sits at the previously committed end.
/// The actor is the only writer, so this is the commit probe used after
/// an ambiguous write/fsync failure; it prevents a retry from appending a
/// duplicate copy of the same record.
fn tail_matches(file: &mut File, base: u64, line: &[u8]) -> Result<bool, Error> {
    if file.metadata()?.len() != base + line.len() as u64 {
        file.seek(SeekFrom::End(0))?;
        return Ok(false);
    }
    let mut got = vec![0; line.len()];
    file.seek(SeekFrom::Start(base))?;
    let read = file.read_exact(&mut got);
    file.seek(SeekFrom::End(0))?;
    read?;
    Ok(got == line)
}

fn repair_truncated_tail(file: &mut File, base: u64) -> Result<(), Error> {
    file.set_len(base)?;
    file.seek(SeekFrom::End(0))?;
    Ok(())
}

/// Append and fsync the truth record. The probe after a write/sync error
/// distinguishes three states: the full line is already present (retry
/// fsync, never duplicate it), a partial tail exists (truncate to the
/// committed base and write once), or nothing landed (write once). A
/// persistent fsync failure is reported as failed even though the bytes
/// may be readable later; that residual uncertainty is explicit. `Ok`
/// always means the record is committed — freshly appended or recovered
/// as already durable at `base` — so the caller advances the watermark
/// either way.
fn commit_journal_line(inner: &mut Inner, line: &[u8]) -> Result<(), Error> {
    let base = inner.committed_len;
    if tail_matches(&mut inner.journal, base, line)? {
        journal_sync_data(inner)?;
        return Ok(());
    }
    if let Err(e) = journal_write_all(inner, line) {
        if tail_matches(&mut inner.journal, base, line)? {
            journal_sync_data(inner)?;
            return Ok(());
        }
        repair_truncated_tail(&mut inner.journal, base)?;
        journal_write_all(inner, line).map_err(|_| e)?;
    }
    if let Err(e) = journal_sync_data(inner) {
        if tail_matches(&mut inner.journal, base, line)? {
            journal_sync_data(inner).map_err(|_| e)?;
            return Ok(());
        }
        repair_truncated_tail(&mut inner.journal, base)?;
        journal_write_all(inner, line)?;
        journal_sync_data(inner)?;
    }
    Ok(())
}

/// Append the truth record first. That append is the commit point: once it
/// is durable, an index failure can never make the write uncommitted.
fn put_inner(inner: &mut Inner, ns: &Namespace, key: &StableId, doc: &Value) -> Result<(), Error> {
    #[cfg(test)]
    if inner.panic_fails > 0 {
        inner.panic_fails -= 1;
        panic!("injected store panic");
    }
    let rec = Record {
        schema_version: RECORD_SCHEMA,
        ns: ns.0.clone(),
        key: key.0.clone(),
        doc: doc.clone(),
    };
    let mut line = serde_json::to_vec(&rec)?;
    line.push(b'\n');
    // A recovered commit still advances the watermark: the bytes are
    // committed either way, and `committed_len` is the base every later
    // tail repair must preserve — a stale base would let a repair
    // truncate this acknowledged record.
    commit_journal_line(inner, &line)?;
    inner.journal_hash.update(&line);
    inner.lines += 1;
    inner.committed_len += line.len() as u64;

    if inner.index.is_some() {
        let hash = hash_hex(&inner.journal_hash);
        let lines = inner.lines;
        let indexed = inner
            .index
            .as_mut()
            .map(|conn| index_put(conn, ns, key, doc, lines, &hash));
        if matches!(indexed, Some(Err(_))) {
            let _ = rebuild_inner_index(inner);
        }
    }
    Ok(())
}

fn index_get(conn: &Connection, ns: &Namespace, key: &StableId) -> Result<Option<Value>, Error> {
    let json = conn
        .query_row(
            "SELECT json FROM docs WHERE ns = ?1 AND key = ?2",
            params![ns.0, key.0],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    json.map(|j| serde_json::from_str(&j).map_err(Error::from))
        .transpose()
}

fn fallback_get(inner: &mut Inner, ns: &Namespace, key: &StableId) -> Result<Option<Value>, Error> {
    let mut found = None;
    scan_journal_file(&mut inner.journal, |r| {
        if r.ns == ns.0 && r.key == key.0 {
            found = Some(r.doc);
        }
    })?;
    Ok(found)
}

fn get_inner(inner: &mut Inner, ns: &Namespace, key: &StableId) -> Result<Option<Value>, Error> {
    if inner.index.is_some() {
        let first = index_get(inner.index.as_ref().expect("checked"), ns, key);
        if let Ok(value) = first {
            return Ok(value);
        }
        if rebuild_inner_index(inner).is_ok() {
            let retry = index_get(inner.index.as_ref().expect("rebuilt"), ns, key);
            if let Ok(value) = retry {
                return Ok(value);
            }
        }
    }
    fallback_get(inner, ns, key)
}

fn index_query(
    conn: &mut Connection,
    ns: &Namespace,
    pred: &Predicate,
) -> Result<Vec<Value>, Error> {
    let mut st = conn.prepare("SELECT json FROM docs WHERE ns = ?1 ORDER BY key")?;
    let rows = st.query_map(params![ns.0], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let doc: Value = serde_json::from_str(&row?)?;
        if pred.matches_json(&doc) {
            out.push(doc);
        }
    }
    Ok(out)
}

fn fallback_query(
    inner: &mut Inner,
    ns: &Namespace,
    pred: &Predicate,
) -> Result<Vec<Value>, Error> {
    let mut projection = BTreeMap::new();
    scan_journal_file(&mut inner.journal, |r| {
        projection.insert((r.ns, r.key), r.doc);
    })?;
    Ok(projection
        .into_iter()
        .filter(|((n, _), _)| n == &ns.0)
        .map(|(_, doc)| doc)
        .filter(|doc| pred.matches_json(doc))
        .collect())
}

fn query_inner(inner: &mut Inner, ns: &Namespace, pred: &Predicate) -> Result<Vec<Value>, Error> {
    if inner.index.is_some() {
        let first = index_query(inner.index.as_mut().expect("checked"), ns, pred);
        if let Ok(value) = first {
            return Ok(value);
        }
        if rebuild_inner_index(inner).is_ok() {
            let retry = index_query(inner.index.as_mut().expect("rebuilt"), ns, pred);
            if let Ok(value) = retry {
                return Ok(value);
            }
        }
    }
    fallback_query(inner, ns, pred)
}

/// The one-completion contract, enforced: a `Reply` dropped unanswered
/// — a panicked command, or a send landing as the actor exits — still
/// delivers an error instead of wedging the caller's pending bookkeeping.
struct AutoReply<T>(Option<Reply<T>>);

impl<T> AutoReply<T> {
    fn new(r: Reply<T>) -> Self {
        Self(Some(r))
    }
    fn call(mut self, r: cv_core::Result<T>) {
        if let Some(f) = self.0.take() {
            f(r)
        }
    }
    fn fail(mut self, err: cv_core::Error) {
        if let Some(f) = self.0.take() {
            f(Err(err))
        }
    }
}

impl<T> Drop for AutoReply<T> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f(Err(store_err("store actor stopped")));
        }
    }
}

enum Command {
    Put {
        ns: Namespace,
        key: StableId,
        doc: Value,
        reply: AutoReply<()>,
    },
    Get {
        ns: Namespace,
        key: StableId,
        reply: AutoReply<Option<Value>>,
    },
    Query {
        ns: Namespace,
        pred: Predicate,
        reply: AutoReply<Vec<Value>>,
    },
    Flush {
        reply: AutoReply<()>,
    },
    /// Arms per-store fault counters on the actor itself, so parallel
    /// stores in the same test process never consume each other's faults.
    #[cfg(test)]
    ArmFaults {
        write: u32,
        sync: u32,
        partial: u32,
        panic: u32,
    },
}

impl Command {
    fn fail(self, err: cv_core::Error) {
        match self {
            Command::Put { reply, .. } => reply.fail(err),
            Command::Get { reply, .. } => reply.fail(err),
            Command::Query { reply, .. } => reply.fail(err),
            Command::Flush { reply } => reply.fail(err),
            #[cfg(test)]
            Command::ArmFaults { .. } => {}
        }
    }
}

#[cfg(test)]
fn put_threads() -> &'static Mutex<Option<(std::thread::ThreadId, std::thread::ThreadId)>> {
    static THREADS: std::sync::OnceLock<
        Mutex<Option<(std::thread::ThreadId, std::thread::ThreadId)>>,
    > = std::sync::OnceLock::new();
    THREADS.get_or_init(|| Mutex::new(None))
}

#[cfg(test)]
fn note_put_thread(slot: usize) {
    let mut threads = put_threads().lock().unwrap_or_else(|e| e.into_inner());
    let (caller, actor) = threads
        .take()
        .unwrap_or_else(|| (std::thread::current().id(), std::thread::current().id()));
    *threads = Some(if slot == 0 {
        (std::thread::current().id(), actor)
    } else {
        (caller, std::thread::current().id())
    });
}

/// Process-local handoff between a closing actor and the next opener of
/// the same store dir. The writer lock only releases when the actor
/// thread exits, so a legitimate same-root reopen waits on this gate
/// instead of racing the previous writer's drain and self-reporting
/// `Locked`. A still-open in-process sibling skips the wait and is
/// reported by the lock attempt itself.
struct ExitGate {
    sender_closed: AtomicBool,
    done: Mutex<bool>,
    wake: Condvar,
}

impl ExitGate {
    fn new() -> Self {
        Self {
            sender_closed: AtomicBool::new(false),
            done: Mutex::new(false),
            wake: Condvar::new(),
        }
    }

    fn sender_dropped(&self) {
        self.sender_closed.store(true, Ordering::SeqCst);
    }

    /// The actor thread reports its own exit; waiting on Drop alone would
    /// deadlock because `await_actor_handoff` keeps a strong `Arc` alive
    /// for the wait, which would hold `done` false for the full window.
    fn finish(&self) {
        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.wake.notify_all();
    }

    /// A closing actor gets a bounded drain window; past it the opener
    /// proceeds and the file lock reports whatever state actually holds.
    fn wait_done(&self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        while !*done {
            let remain = deadline.saturating_duration_since(std::time::Instant::now());
            if remain.is_zero() {
                return;
            }
            let (guard, _) = self
                .wake
                .wait_timeout(done, remain)
                .unwrap_or_else(|e| e.into_inner());
            done = guard;
        }
    }
}

impl Drop for ExitGate {
    fn drop(&mut self) {
        // The last reference is the actor thread's (its own exit) or the
        // store's (when the actor died first); either way the writer lock
        // has been released with the actor's `Inner`.
        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.wake.notify_all();
    }
}

fn exit_gates() -> &'static Mutex<BTreeMap<PathBuf, Vec<Weak<ExitGate>>>> {
    static GATES: std::sync::OnceLock<Mutex<BTreeMap<PathBuf, Vec<Weak<ExitGate>>>>> =
        std::sync::OnceLock::new();
    GATES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Wait for closing actors that still hold this dir's writer lock.
fn await_actor_handoff(dir: &Path) {
    let key = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let pending: Vec<Arc<ExitGate>> = {
        let mut gates = exit_gates().lock().unwrap_or_else(|e| e.into_inner());
        let live = gates.entry(key).or_default();
        live.retain(|w| w.strong_count() > 0);
        live.iter().filter_map(Weak::upgrade).collect()
    };
    for gate in pending {
        if gate.sender_closed.load(Ordering::SeqCst) {
            gate.wait_done();
        }
    }
}

fn panic_detail(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic".to_string()
    }
}

fn actor_loop(rx: Receiver<Command>, mut inner: Inner) {
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Put {
                ns,
                key,
                doc,
                reply,
            } => {
                #[cfg(test)]
                note_put_thread(1);
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    put_inner(&mut inner, &ns, &key, &doc).map_err(store_err)
                }));
                match r {
                    Ok(res) => reply.call(res),
                    Err(p) => {
                        reply.fail(store_err(format!(
                            "store actor panicked: {}",
                            panic_detail(&*p)
                        )));
                        break;
                    }
                }
            }
            Command::Get { ns, key, reply } => {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    get_inner(&mut inner, &ns, &key).map_err(store_err)
                }));
                match r {
                    Ok(res) => reply.call(res),
                    Err(p) => {
                        reply.fail(store_err(format!(
                            "store actor panicked: {}",
                            panic_detail(&*p)
                        )));
                        break;
                    }
                }
            }
            Command::Query { ns, pred, reply } => {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    query_inner(&mut inner, &ns, &pred).map_err(store_err)
                }));
                match r {
                    Ok(res) => reply.call(res),
                    Err(p) => {
                        reply.fail(store_err(format!(
                            "store actor panicked: {}",
                            panic_detail(&*p)
                        )));
                        break;
                    }
                }
            }
            Command::Flush { reply } => reply.call(Ok(())),
            #[cfg(test)]
            Command::ArmFaults {
                write,
                sync,
                partial,
                panic,
            } => {
                inner.write_fails = write;
                inner.sync_fails = sync;
                inner.partial_fails = partial;
                inner.panic_fails = panic;
            }
        }
    }
    // A panic exits the loop with a possibly torn Inner; it must not serve
    // more writes. Fail every reply still queued — a dropped reply wedges
    // the caller's pending bookkeeping — then the actor exits and the
    // writer lock releases so a reopen recovers the tail.
    while let Ok(queued) = rx.try_recv() {
        queued.fail(store_err("store actor stopped"));
    }
}

/// The on-disk `Store`: `.cv/store/docs.jsonl` is truth, the app-data
/// SQLite index serves reads. One writer lock covers the journal and the
/// index for the life of the store. Work runs on this store's actor and
/// every result is delivered by callback; callers never wait for it.
pub struct DiskStore {
    tx: Option<Sender<Command>>,
    gate: Arc<ExitGate>,
}

impl DiskStore {
    /// Blocking open/recovery. This scans the journal and may rebuild the
    /// index; call it from a workspace/open worker, never from a UI frame.
    pub fn open(root: &Path) -> Result<(Self, Report), Error> {
        Self::open_inner(root, false)
    }

    /// Blocking open after forcibly rebuilding the SQLite index. Same
    /// off-frame rule as [`DiskStore::open`].
    pub fn open_rebuilding_index(root: &Path) -> Result<(Self, Report), Error> {
        Self::open_inner(root, true)
    }

    fn send(&self, command: Command) {
        let Some(tx) = &self.tx else {
            command.fail(store_err("store actor stopped"));
            return;
        };
        if let Err(std::sync::mpsc::SendError(command)) = tx.send(command) {
            command.fail(store_err("store actor stopped"));
        }
    }

    /// Closes the store and waits — bounded — for the actor to drain and
    /// exit, releasing its journal, index, and writer-lock handles.
    /// `Drop` deliberately never blocks, so callers that must observe file
    /// teardown deterministically (tests removing the index, workspace
    /// deletion) use this explicit close.
    pub fn close(mut self) {
        self.gate.sender_dropped();
        drop(self.tx.take());
        self.gate.wait_done();
    }

    /// Arms this store's injected-fault counters. Ordered on the actor
    /// queue, so a following `put`/`get`/`query` observes them; each
    /// store's counters are its own, keeping parallel tests isolated.
    #[cfg(test)]
    fn inject_faults(&self, write: u32, sync: u32, partial: u32) {
        self.send(Command::ArmFaults {
            write,
            sync,
            partial,
            panic: 0,
        });
    }

    /// Arms an injected panic inside the next `put`'s commit work.
    #[cfg(test)]
    fn inject_panics(&self, panic: u32) {
        self.send(Command::ArmFaults {
            write: 0,
            sync: 0,
            partial: 0,
            panic,
        });
    }

    /// Test/maintenance barrier. This intentionally rendezvous-waits for
    /// already queued work; production UI code must not call it.
    #[doc(hidden)]
    pub fn flush(&self) -> cv_core::Result<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.send(Command::Flush {
            reply: AutoReply::new(Box::new(move |r| {
                let _ = tx.send(r);
            })),
        });
        rx.recv().map_err(|_| store_err("store actor stopped"))?
    }

    fn open_inner(root: &Path, force_index_rebuild: bool) -> Result<(Self, Report), Error> {
        let cv = root.join(".cv");
        let dir = root.join(DIR);
        let journal_path = dir.join(DOCS);
        let writer_path = dir.join(WRITER_LOCK);
        for p in [&cv, &dir, &journal_path, &writer_path] {
            refuse_symlink(p)?;
        }
        let schema = sidecar::ensure(root, &SCHEMA)?;
        await_actor_handoff(&dir);
        let writer = crate::open::open_create_no_follow(&writer_path)?;
        crate::lock::try_lock_settled(&writer).map_err(|e| match e {
            TryLockError::WouldBlock => Error::Locked(writer_path.clone()),
            TryLockError::Error(e) => Error::Io(e),
        })?;
        let (mut journal, journal_scan, journal_created) = read_journal(&journal_path)?;
        let mut journal_dir_synced = false;
        if journal_created {
            journal.sync_all()?;
            sync_dirs(root, &journal_path)?;
            journal_dir_synced = cfg!(unix);
        }
        let index_dir = crate::paths::create_project_index_dir(root, "store")?;
        let index_path = index_dir.join(INDEX);
        let journal_hash = hash_hex(&journal_scan.hash);
        let mut index_rebuilt = false;
        if force_index_rebuild || needs_rebuild(&index_path, journal_scan.scan.lines, &journal_hash)
        {
            rebuild_index_from_journal(
                &mut journal,
                &index_path,
                journal_scan.scan.lines,
                &journal_hash,
            )?;
            index_rebuilt = true;
        }
        let index = connect_index(&index_path)?;
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let _ = std::fs::remove_file(dir.join(format!("{INDEX}{suffix}")));
        }
        let inner = Inner {
            committed_len: journal_scan.committed_len,
            journal,
            index_path,
            index: Some(index),
            lines: journal_scan.scan.lines,
            journal_hash: journal_scan.hash,
            _writer_lock: writer,
            #[cfg(test)]
            write_fails: 0,
            #[cfg(test)]
            sync_fails: 0,
            #[cfg(test)]
            partial_fails: 0,
            #[cfg(test)]
            panic_fails: 0,
        };
        let scan = journal_scan.scan;
        // Unbounded: a truth sink must never drop an acknowledged put
        // under burst; the actor's fsync pace is the bound, and senders
        // (the frame included) never block on disk.
        let (tx, rx) = channel();
        let gate = Arc::new(ExitGate::new());
        let actor_gate = gate.clone();
        std::thread::Builder::new()
            .name("cv-store-docs".into())
            .spawn(move || {
                actor_loop(rx, inner);
                actor_gate.finish();
            })?;
        let gate_key = std::fs::canonicalize(&dir).unwrap_or(dir);
        exit_gates()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(gate_key)
            .or_default()
            .push(Arc::downgrade(&gate));
        Ok((
            Self { tx: Some(tx), gate },
            Report {
                scan,
                index_rebuilt,
                schema,
                journal_created,
                journal_dir_synced,
            },
        ))
    }
}

impl Drop for DiskStore {
    fn drop(&mut self) {
        // Closing the channel asks the actor to drain queued work and exit.
        // Deliberately do not join it here: Drop can run on the UI thread
        // during workspace switches, and joining would reintroduce the
        // disk/fsync rendezvous this type exists to remove. The exit gate
        // lets a same-root opener serialize the handoff instead.
        self.gate.sender_dropped();
        drop(self.tx.take());
    }
}

impl Store for DiskStore {
    fn put(&self, ns: &Namespace, key: &StableId, doc: &Value, reply: Reply<()>) {
        #[cfg(test)]
        note_put_thread(0);
        self.send(Command::Put {
            ns: ns.clone(),
            key: key.clone(),
            doc: doc.clone(),
            reply: AutoReply::new(reply),
        });
    }

    fn get(&self, ns: &Namespace, key: &StableId, reply: Reply<Option<Value>>) {
        self.send(Command::Get {
            ns: ns.clone(),
            key: key.clone(),
            reply: AutoReply::new(reply),
        });
    }

    fn query(&self, ns: &Namespace, pred: &Predicate, reply: Reply<Vec<Value>>) {
        self.send(Command::Query {
            ns: ns.clone(),
            pred: pred.clone(),
            reply: AutoReply::new(reply),
        });
    }
}

/// The `Store` the shell runs before a workspace binds a `DiskStore`
/// (and when the on-disk store refuses to open): journaled evidence has
/// nowhere durable to go, so it lives in memory for the session and is
/// never attributed to the wrong project.
#[derive(Default)]
pub struct EphemeralStore {
    inner: Mutex<BTreeMap<(Namespace, StableId), Value>>,
}

impl EphemeralStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store for EphemeralStore {
    fn put(&self, ns: &Namespace, key: &StableId, doc: &Value, reply: Reply<()>) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((ns.clone(), key.clone()), doc.clone());
        reply(Ok(()));
    }

    fn get(&self, ns: &Namespace, key: &StableId, reply: Reply<Option<Value>>) {
        let value = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(ns.clone(), key.clone()))
            .cloned();
        reply(Ok(value));
    }

    fn query(&self, ns: &Namespace, pred: &Predicate, reply: Reply<Vec<Value>>) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let docs = inner
            .iter()
            .filter(|((n, _), _)| n == ns)
            .filter(|(_, doc)| pred.matches_json(doc))
            .map(|(_, doc)| doc.clone())
            .collect();
        reply(Ok(docs));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::store::Reply;
    use std::sync::mpsc::channel;

    fn wait<T: Send + 'static>(f: impl FnOnce(Reply<T>)) -> cv_core::Result<T> {
        let (tx, rx) = channel();
        f(Box::new(move |r| {
            let _ = tx.send(r);
        }));
        rx.recv().unwrap()
    }

    #[test]
    fn journal_appends_run_on_the_store_actor_not_the_caller() {
        let root = tempfile::tempdir().unwrap();
        let (store, _) = DiskStore::open(root.path()).unwrap();
        wait(|reply| {
            store.put(
                &Namespace("a".into()),
                &StableId("k".into()),
                &serde_json::json!({}),
                reply,
            )
        })
        .unwrap();
        let (caller, actor) = put_threads()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .expect("put thread ids recorded");
        assert_ne!(caller, actor, "disk work must not run inline");
    }

    #[test]
    fn injected_write_failure_uses_the_commit_probe_instead_of_duplicating() {
        let root = tempfile::tempdir().unwrap();
        let (store, _) = DiskStore::open(root.path()).unwrap();
        store.inject_faults(1, 0, 0);
        wait(|reply| {
            store.put(
                &Namespace("a".into()),
                &StableId("k".into()),
                &serde_json::json!({}),
                reply,
            )
        })
        .unwrap();
        store.flush().unwrap();
        let lines = std::fs::read_to_string(root.path().join(DIR).join(DOCS))
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count();
        assert_eq!(lines, 1, "write recovery must not duplicate the record");
    }

    #[test]
    fn injected_sync_failure_is_retried_on_the_same_committed_tail() {
        let root = tempfile::tempdir().unwrap();
        let (store, _) = DiskStore::open(root.path()).unwrap();
        store.inject_faults(0, 1, 0);
        wait(|reply| {
            store.put(
                &Namespace("a".into()),
                &StableId("k".into()),
                &serde_json::json!({}),
                reply,
            )
        })
        .unwrap();
        store.flush().unwrap();
        let lines = std::fs::read_to_string(root.path().join(DIR).join(DOCS))
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count();
        assert_eq!(lines, 1, "fsync recovery must not duplicate the record");
    }

    #[test]
    fn a_recovered_commit_advances_the_watermark_so_repairs_preserve_it() {
        let root = tempfile::tempdir().unwrap();
        let ns = Namespace("a".into());
        let (store, _) = DiskStore::open(root.path()).unwrap();
        // k1's fsync fails after its bytes land; the commit probe recovers
        // it as already durable at the old base instead of re-appending.
        store.inject_faults(0, 1, 0);
        wait(|reply| store.put(&ns, &StableId("k1".into()), &serde_json::json!({}), reply))
            .unwrap();
        // k2's write lands a torn tail then fails; its repair must rewind
        // to the true committed end — past k1 — not over it.
        store.inject_faults(0, 0, 1);
        wait(|reply| store.put(&ns, &StableId("k2".into()), &serde_json::json!({}), reply))
            .unwrap();
        store.flush().unwrap();
        let journal = std::fs::read_to_string(root.path().join(DIR).join(DOCS)).unwrap();
        let lines: Vec<&str> = journal.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(
            lines.len(),
            2,
            "k1's recovered commit must survive k2's repair"
        );
        assert!(journal.contains("\"k1\"") && journal.contains("\"k2\""));
        store.close();
        let (store, report) = DiskStore::open(root.path()).unwrap();
        assert!(
            !report.index_rebuilt,
            "recovered commits stamp index freshness so reopen stays clean"
        );
        assert_eq!(
            store.get_blocking(&ns, &StableId("k1".into())).unwrap(),
            Some(serde_json::json!({}))
        );
        assert_eq!(
            store.get_blocking(&ns, &StableId("k2".into())).unwrap(),
            Some(serde_json::json!({}))
        );
    }

    #[test]
    fn a_panicking_put_fails_every_reply_and_stops_the_actor() {
        let root = tempfile::tempdir().unwrap();
        let ns = Namespace("a".into());
        let (store, _) = DiskStore::open(root.path()).unwrap();
        store.inject_panics(1);
        // The panicking put must still answer its reply, and the queued
        // put behind it must be failed rather than dropped — a dropped
        // completion wedges every caller's pending bookkeeping.
        let (tx1, rx1) = channel();
        store.put(
            &ns,
            &StableId("k1".into()),
            &serde_json::json!({}),
            Box::new(move |r| {
                let _ = tx1.send(r);
            }),
        );
        let (tx2, rx2) = channel();
        store.put(
            &ns,
            &StableId("k2".into()),
            &serde_json::json!({}),
            Box::new(move |r| {
                let _ = tx2.send(r);
            }),
        );
        let r1 = rx1
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("panicking command's reply still arrives");
        assert!(r1.is_err(), "the panic is reported, not retried as Ok");
        let r2 = rx2
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("queued command's reply still arrives");
        assert!(r2.is_err());
        // The actor is gone: later commands fail fast instead of hanging.
        store.close();
        let (store, _) = DiskStore::open(root.path()).unwrap();
        assert_eq!(
            store.get_blocking(&ns, &StableId("k1".into())).unwrap(),
            None,
            "the panicked put committed nothing"
        );
    }
}

//! Shared lifecycle discipline for rebuildable SQLite projections.
//!
//! Lane crates own their DDL, migrations, record replay, validation shape,
//! and query logic. This module owns only the unsafe lifecycle around them:
//! probe connections close before replacement, replacement databases are
//! built in a same-directory temporary file, installation goes through
//! [`crate::paths::replace_file`], and stale SQLite sidecars are removed in
//! one ordering everywhere.

use rusqlite::types::{FromSql, ToSql};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

/// Open a projection database and apply the lane-owned DDL shape.
pub fn connect_with_ddl(path: &Path, ddl: &str) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(ddl)?;
    Ok(conn)
}

fn close_connection(conn: Connection) -> rusqlite::Result<()> {
    conn.close().map_err(|(_, e)| e)
}

/// Probe whether `path` is too stale, foreign, corrupt, or unreadable to
/// use. The probe connection is closed before this function returns, so a
/// caller may immediately replace the file; on Windows an open handle would
/// make that rename fail with a sharing violation. Every probe or close
/// failure is conservative: the index needs rebuilding.
///
/// `probe` returns `Ok(true)` when the lane-owned schema or freshness
/// contract is stale. The helper deliberately does not interpret either.
pub fn probe_needs_rebuild(
    path: &Path,
    ddl: &str,
    probe: impl FnOnce(&Connection) -> rusqlite::Result<bool>,
) -> bool {
    if !path.is_file() {
        return true;
    }
    let conn = match connect_with_ddl(path, ddl) {
        Ok(conn) => conn,
        Err(_) => return true,
    };
    let verdict = probe(&conn);
    let closed = close_connection(conn);
    !matches!((verdict, closed), (Ok(false), Ok(())))
}

/// Build a complete replacement database beside `path`, close it, then
/// install it by same-directory rename. Target sidecars are removed before
/// and after the rename: SQLite would otherwise replay a leftover WAL or
/// hot journal into the replacement and restore the stale shape. Temporary
/// sidecars are removed on every outcome.
///
/// `rebuild` is the lane-owned replay. It runs before installation; if it
/// fails, the old target remains in place and the temporary database is
/// discarded.
pub fn replace_with_rebuild<E>(
    path: &Path,
    ddl: &str,
    rebuild: impl FnOnce(&mut Connection) -> Result<(), E>,
) -> Result<(), E>
where
    E: From<std::io::Error> + From<rusqlite::Error>,
{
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
        let mut conn = connect_with_ddl(tmp_path, ddl).map_err(E::from)?;
        let built = rebuild(&mut conn);
        let closed = close_connection(conn);
        match (built, closed) {
            (Err(e), _) => return Err(e),
            (Ok(()), Err(e)) => return Err(E::from(e)),
            (Ok(()), Ok(())) => {}
        }
        crate::paths::remove_sqlite_sidecars(path)?;
        crate::paths::replace_file(tmp_path, path)?;
        crate::paths::remove_sqlite_sidecars(path)?;
        Ok(())
    })();
    let _ = crate::paths::remove_sqlite_sidecars(tmp_path);
    result
}

/// Read one freshness value from the common key/value `meta` table shape.
/// Lane crates still own that table's DDL and the meaning of their keys;
/// this helper exists only for lanes whose schemas deliberately share the
/// shape.
pub fn meta_value<T: FromSql>(conn: &Connection, key: &str) -> rusqlite::Result<Option<T>> {
    conn.query_row("SELECT v FROM meta WHERE k = ?1", params![key], |r| {
        r.get::<_, T>(0)
    })
    .optional()
}

/// Write one freshness value in the common key/value `meta` table shape.
pub fn upsert_meta_value(conn: &Connection, key: &str, value: impl ToSql) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta (k, v) VALUES (?1, ?2)
         ON CONFLICT(k) DO UPDATE SET v = excluded.v",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::path::PathBuf;

    const DDL: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS entries (id TEXT PRIMARY KEY, body TEXT NOT NULL);
";

    #[derive(Debug)]
    enum TestError {
        Io(io::Error),
        Sql(rusqlite::Error),
        Build,
    }

    impl std::fmt::Display for TestError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Io(e) => write!(f, "io: {e}"),
                Self::Sql(e) => write!(f, "sqlite: {e}"),
                Self::Build => write!(f, "build failed"),
            }
        }
    }

    impl From<io::Error> for TestError {
        fn from(e: io::Error) -> Self {
            Self::Io(e)
        }
    }

    impl From<rusqlite::Error> for TestError {
        fn from(e: rusqlite::Error) -> Self {
            Self::Sql(e)
        }
    }

    fn install(path: &Path, rows: &[(&str, &str)], journal_len: i64) -> Result<(), TestError> {
        replace_with_rebuild(path, DDL, |conn| {
            let tx = conn.transaction()?;
            for (id, body) in rows {
                tx.execute(
                    "INSERT INTO entries (id, body) VALUES (?1, ?2)",
                    params![id, body],
                )?;
            }
            upsert_meta_value(&tx, "index_schema", 1_i64)?;
            upsert_meta_value(&tx, "journal_len", journal_len)?;
            tx.commit()?;
            Ok(())
        })
    }

    fn entries(path: &Path) -> Vec<(String, String)> {
        let conn = Connection::open(path).unwrap();
        let mut st = conn
            .prepare("SELECT id, body FROM entries ORDER BY id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    }

    fn only_owned_tables(conn: &Connection) -> rusqlite::Result<bool> {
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
        Ok(tables == ["entries", "meta"])
    }

    fn freshness_probe(path: &Path, journal_len: i64) -> bool {
        probe_needs_rebuild(path, DDL, |conn| {
            Ok(meta_value::<i64>(conn, "index_schema")? != Some(1)
                || meta_value::<i64>(conn, "journal_len")? != Some(journal_len)
                || !only_owned_tables(conn)?)
        })
    }

    fn copy_sidecar_set(src: &Path, dst: &Path) {
        for suffix in ["", "-wal"] {
            let mut from = src.as_os_str().to_os_string();
            from.push(suffix);
            let mut to = dst.as_os_str().to_os_string();
            to.push(suffix);
            std::fs::copy(&from, &to).unwrap();
        }
    }

    fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
        let mut p = path.as_os_str().to_os_string();
        p.push(suffix);
        PathBuf::from(p)
    }

    #[test]
    fn a_missing_index_needs_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        assert!(freshness_probe(&dir.path().join("index.sqlite"), 0));
    }

    #[test]
    fn matching_freshness_metadata_does_not_need_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("a", "original")], 2).unwrap();

        assert!(!freshness_probe(&path, 2));
    }

    #[test]
    fn upserted_freshness_metadata_replaces_the_prior_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("a", "original")], 1).unwrap();
        let conn = Connection::open(&path).unwrap();
        upsert_meta_value(&conn, "journal_len", 2_i64).unwrap();
        conn.close().unwrap();

        assert!(!freshness_probe(&path, 2));
    }

    #[test]
    fn a_stale_journal_length_needs_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("a", "original")], 2).unwrap();

        assert!(freshness_probe(&path, 3));
    }

    #[test]
    fn a_stale_schema_version_needs_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("a", "original")], 2).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute("UPDATE meta SET v = 2 WHERE k = 'index_schema'", [])
            .unwrap();
        conn.close().unwrap();

        assert!(freshness_probe(&path, 2));
    }

    #[test]
    fn a_foreign_schema_object_needs_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("a", "original")], 2).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE foreign_debris(x)")
            .unwrap();
        conn.close().unwrap();

        assert!(freshness_probe(&path, 2));
    }

    #[test]
    fn a_corrupt_database_needs_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("a", "original")], 2).unwrap();
        std::fs::write(&path, b"not a sqlite database").unwrap();

        assert!(freshness_probe(&path, 2));
    }

    #[test]
    fn a_closed_probe_lets_the_next_rebuild_replace_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("old", "target")], 1).unwrap();
        assert!(freshness_probe(&path, 2));

        install(&path, &[("new", "replacement")], 2).unwrap();

        assert_eq!(
            entries(&path),
            vec![("new".to_string(), "replacement".to_string())]
        );
    }

    #[test]
    fn replacement_installs_the_new_projection_and_drops_stale_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("old", "target")], 1).unwrap();

        // Leave a valid foreign database plus its un-checkpointed WAL at
        // the target path. Without cleanup, SQLite would replay that WAL
        // into the replacement after the rename.
        let victim_dir = tempfile::tempdir().unwrap();
        let victim_path = victim_dir.path().join("victim.sqlite");
        let victim = Connection::open(&victim_path).unwrap();
        victim
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE victim(x);
                 INSERT INTO victim VALUES (1);",
            )
            .unwrap();
        copy_sidecar_set(&victim_path, &path);
        drop(victim);

        install(&path, &[("new", "replacement")], 2).unwrap();
        assert_eq!(
            entries(&path),
            vec![("new".to_string(), "replacement".to_string())]
        );
        let check = Connection::open(&path).unwrap();
        let mut victim_shape = check
            .prepare("SELECT name FROM sqlite_master WHERE name = 'victim'")
            .unwrap();
        assert!(
            !victim_shape.exists([]).unwrap(),
            "a stale WAL must not restore the foreign shape"
        );
        for suffix in ["-journal", "-wal", "-shm"] {
            assert!(
                !sidecar_path(&path, suffix).exists(),
                "{suffix} sidecar survived replacement"
            );
        }
    }

    #[test]
    fn rebuild_failure_preserves_the_old_target_and_removes_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        install(&path, &[("old", "target")], 1).unwrap();
        let before = entries(&path);

        let err = replace_with_rebuild(&path, DDL, |conn| {
            let tx = conn.transaction()?;
            tx.execute("INSERT INTO entries VALUES ('new', 'discarded')", [])?;
            tx.commit()?;
            Err(TestError::Build)
        })
        .unwrap_err();
        assert!(matches!(err, TestError::Build));
        assert_eq!(entries(&path), before, "the target is untouched");

        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().starts_with("index-rebuild-"))
            .collect();
        assert!(leftovers.is_empty(), "temporary debris: {leftovers:?}");
    }
}

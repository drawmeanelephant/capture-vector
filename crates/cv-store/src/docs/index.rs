use super::{Error, Inner, hash_hex, scan_journal_file};
use cv_core::id::StableId;
use cv_core::store::{Namespace, Predicate, Value};
use rusqlite::{Connection, OptionalExtension, params};
use std::fs::File;
use std::path::Path;

const INDEX_SCHEMA: &str = "2";

const INDEX_DDL: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS docs (
  ns TEXT NOT NULL, key TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY (ns, key));
";

pub(super) fn connect_index(path: &Path) -> Result<Connection, Error> {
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
pub(super) fn needs_rebuild(path: &Path, lines: u64, journal_hash: &str) -> bool {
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
pub(super) fn rebuild_index_from_journal(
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

fn close_index(conn: Connection) {
    match conn.close() {
        Ok(()) => {}
        Err((conn, _)) => drop(conn),
    }
}

pub(super) fn index_put(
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

pub(super) fn rebuild_inner_index(inner: &mut Inner) -> Result<(), Error> {
    if let Some(conn) = inner.index.take() {
        close_index(conn);
    }
    let hash = hash_hex(&inner.journal_hash);
    rebuild_index_from_journal(&mut inner.journal, &inner.index_path, inner.lines, &hash)?;
    inner.index = Some(connect_index(&inner.index_path)?);
    Ok(())
}

pub(super) fn index_get(
    conn: &Connection,
    ns: &Namespace,
    key: &StableId,
) -> Result<Option<Value>, Error> {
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

pub(super) fn index_query(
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

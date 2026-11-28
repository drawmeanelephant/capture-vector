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
    wait(|reply| store.put(&ns, &StableId("k1".into()), &serde_json::json!({}), reply)).unwrap();
    // k2's write lands a torn tail then fails; its repair must rewind
    // to the true committed end — past k1 — not over it.
    store.inject_faults(0, 0, 1);
    wait(|reply| store.put(&ns, &StableId("k2".into()), &serde_json::json!({}), reply)).unwrap();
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

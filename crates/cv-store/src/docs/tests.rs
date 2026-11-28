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
fn a_failed_retry_write_leaves_no_remnant_for_the_next_append_to_fuse_into() {
    let root = tempfile::tempdir().unwrap();
    let ns = Namespace("a".into());
    let (store, _) = DiskStore::open(root.path()).unwrap();
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k1".into()),
            &serde_json::json!({"v": 1}),
            reply,
        )
    })
    .unwrap();
    // The first write fails cleanly and its retry lands a torn tail:
    // the put is refused. The remnant must not linger past the committed
    // base — the next acknowledged append would fuse into it as one
    // undecodable line and the acknowledged record would vanish on scan.
    store.inject_faults(1, 0, 1);
    let r = wait(|reply| {
        store.put(
            &ns,
            &StableId("k2".into()),
            &serde_json::json!({"v": 2}),
            reply,
        )
    });
    assert!(r.is_err(), "the retrying write still reports the failure");
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k3".into()),
            &serde_json::json!({"v": 3}),
            reply,
        )
    })
    .unwrap();
    store.flush().unwrap();
    store.close();
    let (store, report) = DiskStore::open(root.path()).unwrap();
    assert_eq!(report.scan.undecodable, 0, "no fused remnant may survive");
    assert_eq!(report.scan.torn_bytes, 0);
    assert_eq!(
        store.get_blocking(&ns, &StableId("k1".into())).unwrap(),
        Some(serde_json::json!({"v": 1}))
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k2".into())).unwrap(),
        None,
        "the refused put stays absent"
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k3".into())).unwrap(),
        Some(serde_json::json!({"v": 3}))
    );
}

#[test]
fn a_failed_sync_leaves_no_unacknowledged_line_for_later_repairs_to_straddle() {
    let root = tempfile::tempdir().unwrap();
    let ns = Namespace("a".into());
    let (store, _) = DiskStore::open(root.path()).unwrap();
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k1".into()),
            &serde_json::json!({"v": 1}),
            reply,
        )
    })
    .unwrap();
    // The write lands and both fsync attempts fail: the put is refused.
    // Its durable-but-unacknowledged line must not linger past
    // `committed_len` — it would resurrect on scan, and it offsets the
    // real end of file so the next tail repair cuts inside an
    // acknowledged record.
    store.inject_faults(0, 2, 0);
    let r = wait(|reply| {
        store.put(
            &ns,
            &StableId("k2".into()),
            &serde_json::json!({"v": 2}),
            reply,
        )
    });
    assert!(r.is_err(), "the unretryable fsync still reports failure");
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k3".into()),
            &serde_json::json!({"v": 3}),
            reply,
        )
    })
    .unwrap();
    // A later write fault repairs at the committed base; k3's
    // acknowledged record must be exactly what the repair preserves.
    store.inject_faults(1, 0, 0);
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k4".into()),
            &serde_json::json!({"v": 4}),
            reply,
        )
    })
    .unwrap();
    store.flush().unwrap();
    store.close();
    let (store, report) = DiskStore::open(root.path()).unwrap();
    assert_eq!(
        (report.scan.undecodable, report.scan.torn_bytes),
        (0, 0),
        "the scan must see the watermark's truth, not its wreckage"
    );
    for (key, want) in [("k1", true), ("k2", false), ("k3", true), ("k4", true)] {
        assert_eq!(
            store
                .get_blocking(&ns, &StableId(key.into()))
                .unwrap()
                .is_some(),
            want,
            "{key}: acknowledged records persist, refused writes do not"
        );
    }
}

#[test]
fn a_failed_rewind_of_a_torn_tail_is_repaired_before_the_next_append() {
    let root = tempfile::tempdir().unwrap();
    let ns = Namespace("a".into());
    let (store, _) = DiskStore::open(root.path()).unwrap();
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k1".into()),
            &serde_json::json!({"v": 1}),
            reply,
        )
    })
    .unwrap();
    // The first write fails cleanly, the retry lands half a line and fails,
    // and the final failed-commit rewind fails too. Without a dirty-tail
    // barrier the next acknowledged append fuses into that remnant.
    store.inject_faults_with_rewind(1, 0, 1, 1);
    let r = wait(|reply| {
        store.put(
            &ns,
            &StableId("k2".into()),
            &serde_json::json!({"v": 2}),
            reply,
        )
    });
    assert!(r.is_err(), "the failed retry still refuses the put");
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k3".into()),
            &serde_json::json!({"v": 3}),
            reply,
        )
    })
    .unwrap();
    store.close();
    let (store, report) = DiskStore::open(root.path()).unwrap();
    assert_eq!(
        (report.scan.undecodable, report.scan.torn_bytes),
        (0, 0),
        "the next commit must repair the dirty tail before appending"
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k1".into())).unwrap(),
        Some(serde_json::json!({"v": 1}))
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k2".into())).unwrap(),
        None,
        "the refused put stays absent"
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k3".into())).unwrap(),
        Some(serde_json::json!({"v": 3}))
    );
}

#[test]
fn a_failed_rewind_of_a_complete_tail_is_repaired_before_the_next_append() {
    let root = tempfile::tempdir().unwrap();
    let ns = Namespace("a".into());
    let (store, _) = DiskStore::open(root.path()).unwrap();
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k1".into()),
            &serde_json::json!({"v": 1}),
            reply,
        )
    })
    .unwrap();
    // Both sync attempts fail after the complete line lands, and the final
    // failed-commit rewind fails too. Without a dirty-tail barrier that
    // refused line silently resurrects when the journal is scanned.
    store.inject_faults_with_rewind(0, 2, 0, 1);
    let r = wait(|reply| {
        store.put(
            &ns,
            &StableId("k2".into()),
            &serde_json::json!({"v": 2}),
            reply,
        )
    });
    assert!(r.is_err(), "the failed sync still refuses the put");
    wait(|reply| {
        store.put(
            &ns,
            &StableId("k3".into()),
            &serde_json::json!({"v": 3}),
            reply,
        )
    })
    .unwrap();
    store.close();
    let (store, report) = DiskStore::open(root.path()).unwrap();
    assert_eq!(
        (report.scan.undecodable, report.scan.torn_bytes),
        (0, 0),
        "the next commit must restore a clean committed tail"
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k1".into())).unwrap(),
        Some(serde_json::json!({"v": 1}))
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k2".into())).unwrap(),
        None,
        "the refused complete line must not resurrect"
    );
    assert_eq!(
        store.get_blocking(&ns, &StableId("k3".into())).unwrap(),
        Some(serde_json::json!({"v": 3}))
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

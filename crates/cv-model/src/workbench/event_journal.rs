//! Envelope idempotency and shell-journal durability state.

use super::delivery::Inbox;
use super::outcome_retention::digest;
use super::{Inbound, JOURNAL};
use cv_core::events::{AppEvent, Cursor, Envelope, EventId, SessionId, SnapshotEpoch};
use cv_core::id::{StableId, WorkspaceId};
use cv_core::store::{Namespace, Store};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) enum CommitKind {
    New,
    Duplicate { retry_journal: bool },
}

pub(crate) enum JournalOutcomeState {
    Ignored,
    Durable,
    Failed,
}

fn mint_local_session() -> SessionId {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = COUNTER.fetch_add(1, Ordering::SeqCst) + 1;
    SessionId(format!("shell-{:x}-{:x}-{n:x}", std::process::id(), nanos))
}

/// The shell event journal as a small state machine. `seen` is the
/// contract idempotency key, `journal_pending` means the store accepted a
/// write whose durable outcome is still in flight, and `unjournaled` means
/// the event was applied but its last durable outcome failed. A replay of
/// an unjournaled event is the retry trigger; it is never recommitted.
pub(crate) struct EventJournal {
    seen: BTreeSet<(String, u64)>,
    unjournaled: BTreeSet<String>,
    journal_pending: BTreeSet<String>,
    store_generation: u64,
    local_seq: u64,
    local_session: SessionId,
}

impl EventJournal {
    pub(crate) fn new() -> Self {
        Self {
            seen: BTreeSet::new(),
            unjournaled: BTreeSet::new(),
            journal_pending: BTreeSet::new(),
            store_generation: 0,
            local_seq: 0,
            local_session: mint_local_session(),
        }
    }

    /// Project reset clears event idempotency and write state for the
    /// replacement module generation. The local shell session itself is
    /// collision-safe across resets, so it keeps minting in the same session.
    pub(crate) fn reset(&mut self) {
        self.seen.clear();
        self.unjournaled.clear();
        self.journal_pending.clear();
    }

    /// Installing a store starts a new durability generation. Late outcomes
    /// from the older store are ignored; pending writes are not replayed into
    /// the replacement merely because their outcome never arrived.
    pub(crate) fn install_store(&mut self) {
        self.store_generation += 1;
        self.journal_pending.clear();
        self.unjournaled.clear();
    }

    pub(crate) fn classify(&mut self, env: &Envelope) -> CommitKind {
        if !self.seen.insert((env.event_id.0.clone(), digest(env))) {
            return CommitKind::Duplicate {
                retry_journal: self.unjournaled.contains(&env.event_id.0),
            };
        }
        CommitKind::New
    }

    /// Enqueue one durable write unless the store already accepted one for
    /// this event. The durable outcome returns through `outcome_inbox`; this
    /// method never waits for it.
    pub(crate) fn write(&mut self, env: &Envelope, store: &dyn Store, outcome_inbox: Inbox) {
        let id = env.event_id.0.clone();
        if self.journal_pending.contains(&id) {
            return;
        }
        let doc = serde_json::to_value(env).unwrap_or(serde_json::Value::Null);
        let generation = self.store_generation;
        let outcome_id = id.clone();
        self.journal_pending.insert(id.clone());
        store.put(
            &Namespace(JOURNAL.into()),
            &StableId(id),
            &doc,
            Box::new(move |result| {
                outcome_inbox.send(Inbound::JournalOutcome {
                    store_generation: generation,
                    event_id: outcome_id,
                    result: result.map_err(|e| e.to_string()),
                });
            }),
        );
    }

    pub(crate) fn finish(
        &mut self,
        store_generation: u64,
        event_id: &str,
        result: Result<(), String>,
    ) -> JournalOutcomeState {
        if store_generation != self.store_generation || !self.journal_pending.remove(event_id) {
            return JournalOutcomeState::Ignored;
        }
        match result {
            Ok(()) => {
                self.unjournaled.remove(event_id);
                JournalOutcomeState::Durable
            }
            Err(_) => {
                self.unjournaled.insert(event_id.to_string());
                JournalOutcomeState::Failed
            }
        }
    }

    pub(crate) fn pending_len(&self) -> usize {
        self.journal_pending.len()
    }

    pub(crate) fn local_envelope(
        &mut self,
        snapshot_epoch: u64,
        payload: AppEvent,
    ) -> Result<Envelope, ()> {
        let Some(seq) = self.local_seq.checked_add(1) else {
            return Err(());
        };
        self.local_seq = seq;
        Ok(Envelope {
            cause: None,
            workspace: WorkspaceId("local".into()),
            snapshot_epoch: SnapshotEpoch(snapshot_epoch),
            build_id: None,
            cursor: Cursor {
                session: self.local_session.clone(),
                seq,
            },
            event_id: EventId(format!("{}-{seq}", self.local_session.0)),
            payload,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::delivery::EventQueue;
    use cv_core::events::shell::{DegradedReason, ShellEvent};
    use cv_core::store::{Predicate, Reply, Value};
    use std::sync::Mutex;

    fn envelope(id: &str) -> Envelope {
        Envelope {
            cause: None,
            workspace: WorkspaceId("ws".into()),
            snapshot_epoch: SnapshotEpoch(0),
            build_id: None,
            cursor: Cursor {
                session: SessionId("journal-test".into()),
                seq: 1,
            },
            event_id: EventId(id.into()),
            payload: AppEvent::Shell(ShellEvent::Degraded {
                reason: DegradedReason::BuildFailed,
            }),
        }
    }

    #[derive(Default)]
    struct ManualStore {
        puts: Mutex<Vec<Reply<()>>>,
    }

    impl Store for ManualStore {
        fn put(&self, _: &Namespace, _: &StableId, _: &Value, reply: Reply<()>) {
            self.puts.lock().unwrap().push(reply);
        }
        fn get(&self, _: &Namespace, _: &StableId, _: Reply<Option<Value>>) {
            unreachable!()
        }
        fn query(&self, _: &Namespace, _: &Predicate, _: Reply<Vec<Value>>) {
            unreachable!()
        }
    }

    fn take_reply(store: &ManualStore) -> Reply<()> {
        store.puts.lock().unwrap().pop().expect("a journal write")
    }

    #[test]
    fn a_failed_write_is_retried_by_replay_and_success_retires_the_retry() {
        let mut journal = EventJournal::new();
        let env = envelope("event-a");
        assert!(matches!(journal.classify(&env), CommitKind::New));

        let store = ManualStore::default();
        journal.write(&env, &store, EventQueue::new().inbox());
        assert_eq!(journal.pending_len(), 1);
        journal.write(&env, &store, EventQueue::new().inbox());
        assert_eq!(
            store.puts.lock().unwrap().len(),
            1,
            "pending writes coalesce"
        );

        drop(take_reply(&store));
        assert!(matches!(
            journal.finish(0, "event-a", Err("disk full".into())),
            JournalOutcomeState::Failed
        ));
        assert!(matches!(
            journal.classify(&env),
            CommitKind::Duplicate {
                retry_journal: true
            }
        ));
        assert!(matches!(
            journal.classify(&env),
            CommitKind::Duplicate {
                retry_journal: true
            }
        ));

        journal.write(&env, &store, EventQueue::new().inbox());
        assert_eq!(
            store.puts.lock().unwrap().len(),
            1,
            "the replay enqueued one retry"
        );
        assert!(matches!(
            journal.finish(0, "event-a", Ok(())),
            JournalOutcomeState::Durable
        ));
        assert!(matches!(
            journal.classify(&env),
            CommitKind::Duplicate {
                retry_journal: false
            }
        ));
    }

    #[test]
    fn installing_a_store_invalidates_prior_write_outcomes() {
        let mut journal = EventJournal::new();
        let env = envelope("event-b");
        assert!(matches!(journal.classify(&env), CommitKind::New));
        let store = ManualStore::default();
        journal.write(&env, &store, EventQueue::new().inbox());

        journal.install_store();
        assert!(matches!(
            journal.finish(0, "event-b", Ok(())),
            JournalOutcomeState::Ignored
        ));
        assert_eq!(journal.pending_len(), 0);
    }

    #[test]
    fn local_shell_envelopes_mint_monotonic_ids_in_one_collision_safe_session() {
        let mut journal = EventJournal::new();
        let first = journal
            .local_envelope(
                7,
                AppEvent::Shell(ShellEvent::Degraded {
                    reason: DegradedReason::BuildFailed,
                }),
            )
            .unwrap();
        let second = journal
            .local_envelope(
                7,
                AppEvent::Shell(ShellEvent::Degraded {
                    reason: DegradedReason::WatchDead,
                }),
            )
            .unwrap();
        assert_eq!(first.cursor.session, second.cursor.session);
        assert_eq!(first.cursor.seq + 1, second.cursor.seq);
        assert_ne!(first.event_id, second.event_id);
        assert_eq!(first.snapshot_epoch, SnapshotEpoch(7));
    }
}

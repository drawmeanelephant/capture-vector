//! Generation-spanning outcome routing and bounded foreign-workspace retention.

use super::delivery::Waker;
use super::outcome_retention::{dedupe_outcome_copies, enforce_outcome_retention};
use crate::workspace_key::WorkspaceKey;
use cv_core::events::Envelope;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Generation-independent terminal engine outcomes. Unlike [`Inbox`](super::Inbox), this
/// queue deliberately survives `reset_project`: workspace-stable operations
/// such as migration adoption can finish while the shell is between
/// generations, and their outcomes are committed by whichever generation of
/// the owning workspace instance the user ends in. The sequence is causal
/// data shared with live delivery, not a drain-order policy; replays reuse
/// the first minted sequence. Delivery of the same envelope through a live
/// inbox is deduplicated by the normal commit idempotency key.
#[derive(Clone)]
pub struct OutcomeSink {
    tx: Sender<(u64, WorkspaceKey, Envelope)>,
    waker: Arc<Mutex<Option<Waker>>>,
    causal: Arc<AtomicU64>,
    send_lock: Arc<Mutex<()>>,
}

impl OutcomeSink {
    /// Send an outcome and return its causal sequence. Journal replays must
    /// reuse that returned stamp with [`OutcomeSink::send_stamped_for`]:
    /// replay time is not the event's causal time.
    pub fn send_for(&self, workspace: WorkspaceKey, env: Envelope) -> u64 {
        let (seq, sent) = {
            let _send = self.send_lock.lock().unwrap_or_else(|e| e.into_inner());
            let seq = self.causal.fetch_add(1, Ordering::SeqCst) + 1;
            (seq, self.publish(seq, workspace, env))
        };
        self.wake(sent);
        seq
    }

    /// Republish an outcome with the causal sequence minted when its terminal
    /// fact first occurred. This is for journal replay only; fresh outcomes
    /// must use [`OutcomeSink::send_for`].
    pub fn send_stamped_for(&self, seq: u64, workspace: WorkspaceKey, env: Envelope) {
        let sent = {
            let _send = self.send_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.publish(seq, workspace, env)
        };
        self.wake(sent);
    }

    fn publish(&self, seq: u64, workspace: WorkspaceKey, env: Envelope) -> bool {
        self.tx.send((seq, workspace, env)).is_ok()
    }

    fn wake(&self, sent: bool) {
        if sent
            && let Some(w) = self
                .waker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
        {
            w();
        }
    }
}

pub(crate) struct RoutedOutcomes {
    pub(crate) ready: Vec<(u64, Envelope)>,
    pub(crate) evicted: usize,
    pub(crate) identity_degraded: Option<(String, String)>,
}

/// Generation-spanning outcome queue plus the retention state machine for
/// outcomes whose owning workspace instance is not open. The channel itself
/// survives project resets; identity disclosures are reset with the module
/// generation so the replacement AppState can represent them again.
pub(crate) struct OutcomeRouter {
    tx: Sender<(u64, WorkspaceKey, Envelope)>,
    rx: Receiver<(u64, WorkspaceKey, Envelope)>,
    send_lock: Arc<Mutex<()>>,
    pending: Vec<(u64, WorkspaceKey, Envelope)>,
    identity_disclosures: BTreeSet<String>,
}

impl OutcomeRouter {
    pub(crate) fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            send_lock: Arc::new(Mutex::new(())),
            pending: Vec::new(),
            identity_disclosures: BTreeSet::new(),
        }
    }

    pub(crate) fn sink(
        &self,
        waker: Arc<Mutex<Option<Waker>>>,
        causal: Arc<AtomicU64>,
    ) -> OutcomeSink {
        OutcomeSink {
            tx: self.tx.clone(),
            waker,
            causal,
            send_lock: self.send_lock.clone(),
        }
    }

    pub(crate) fn reset_workspace_evidence(&mut self) {
        self.identity_disclosures.clear();
    }

    /// Drain newly arrived outcomes and reevaluate held ones against the
    /// currently open workspace instance. Foreign outcomes remain retained
    /// under the documented bounds; exact republished copies collapse before
    /// accounting so journal replay cannot spend the budget twice.
    pub(crate) fn route(&mut self, current_key: Option<&WorkspaceKey>) -> RoutedOutcomes {
        let mut pending = std::mem::take(&mut self.pending);
        while let Ok(env) = self.rx.try_recv() {
            pending.push(env);
        }
        dedupe_outcome_copies(&mut pending);
        let mut keep = Vec::new();
        let mut ready = Vec::new();
        for (seq, key, env) in pending {
            let current = current_key.is_some_and(|current| current.same_instance(&key));
            if current {
                ready.push((seq, env));
            } else {
                keep.push((seq, key, env));
            }
        }
        let evicted = enforce_outcome_retention(&mut keep);
        self.pending = keep;

        let identity_degraded = current_key.and_then(|key| {
            let error = key.instance_error()?;
            let path = key.path().display().to_string();
            let disclosure_key = format!("{path}::{error}");
            self.identity_disclosures
                .insert(disclosure_key)
                .then(|| (path, error.to_string()))
        });

        RoutedOutcomes {
            ready,
            evicted,
            identity_degraded,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cv_core::events::shell::{DegradedReason, ShellEvent};
    use cv_core::events::{AppEvent, Cursor, EventId, SessionId, SnapshotEpoch};
    use cv_core::id::WorkspaceId;
    use std::path::PathBuf;

    fn outcome(id: &str) -> Envelope {
        Envelope {
            cause: None,
            workspace: WorkspaceId("ws".into()),
            snapshot_epoch: SnapshotEpoch(0),
            build_id: None,
            cursor: Cursor {
                session: SessionId("outcome-router-test".into()),
                seq: 1,
            },
            event_id: EventId(id.into()),
            payload: AppEvent::Shell(ShellEvent::Degraded {
                reason: DegradedReason::BuildFailed,
            }),
        }
    }

    fn key(path: &str, file: u64) -> WorkspaceKey {
        WorkspaceKey::new(PathBuf::from(path), Some((7, file)))
    }

    fn sink_for(router: &OutcomeRouter) -> OutcomeSink {
        router.sink(Arc::new(Mutex::new(None)), Arc::new(AtomicU64::new(1)))
    }

    #[test]
    fn foreign_outcomes_wait_for_the_owning_workspace_instance() {
        let mut router = OutcomeRouter::new();
        let sink = sink_for(&router);
        sink.send_for(key("owner", 1), outcome("owned"));

        let foreign = key("other", 2);
        let routed = router.route(Some(&foreign));
        assert!(routed.ready.is_empty());
        assert_eq!(router.pending.len(), 1);

        let owner = key("owner", 1);
        let routed = router.route(Some(&owner));
        assert_eq!(routed.ready.len(), 1);
        assert!(router.pending.is_empty());
    }

    #[test]
    fn retention_evicts_the_causally_oldest_foreign_outcome() {
        let mut router = OutcomeRouter::new();
        let sink = sink_for(&router);
        sink.send_stamped_for(1000, key("owner", 1), outcome("newest"));
        for i in 0..64u64 {
            sink.send_stamped_for(i + 1, key("owner", 1), outcome(&format!("older-{i}")));
        }

        let foreign = key("other", 2);
        let routed = router.route(Some(&foreign));
        assert_eq!(routed.evicted, 1);
        assert_eq!(router.pending.len(), 64);
        assert!(
            router
                .pending
                .iter()
                .any(|(_, _, env)| env.event_id.0 == "newest")
        );
        assert!(
            !router
                .pending
                .iter()
                .any(|(_, _, env)| env.event_id.0 == "older-0")
        );
    }

    #[test]
    fn republished_copies_do_not_spend_unique_retention_budget() {
        let mut router = OutcomeRouter::new();
        let sink = sink_for(&router);
        let env = outcome("same-outcome");
        let seq = sink.send_for(key("owner", 1), env.clone());
        sink.send_stamped_for(seq, key("owner", 1), env);
        for i in 0..63u64 {
            sink.send_stamped_for(100 + i, key("owner", 1), outcome(&format!("unique-{i}")));
        }

        let foreign = key("other", 2);
        let routed = router.route(Some(&foreign));
        assert_eq!(routed.evicted, 0);
        assert_eq!(router.pending.len(), 64);
        assert!(
            router
                .pending
                .iter()
                .filter(|(_, _, env)| env.event_id.0 == "same-outcome")
                .count()
                == 1
        );
    }

    #[test]
    fn identity_evidence_is_disclosed_once_until_workspace_evidence_resets() {
        let mut router = OutcomeRouter::new();
        let degraded = WorkspaceKey::with_instance_error(
            PathBuf::from("owner"),
            Some((7, 1)),
            "instance token is not utf-8".into(),
        );

        let first = router.route(Some(&degraded));
        assert!(first.identity_degraded.is_some());
        let second = router.route(Some(&degraded));
        assert!(second.identity_degraded.is_none());

        router.reset_workspace_evidence();
        let after_reset = router.route(Some(&degraded));
        assert!(after_reset.identity_degraded.is_some());
    }
}

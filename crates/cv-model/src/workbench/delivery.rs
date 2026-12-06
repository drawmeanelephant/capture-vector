//! Live-generation event delivery: one causal inbox, snapshot coalescing,
//! and the wake handle shared by shell workers.

use super::ShellEffect;
use crate::module::ProjectSnapshot;
use crate::status::StatusNotice;
use cv_core::engine::{EventSink, WatchHandle};
use cv_core::events::shell::DegradedReason;
use cv_core::events::{Envelope, SessionId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};

/// Same shape as `rune::Waker`, without importing rune.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Something a background thread (engine boot, watch pump) hands the UI
/// loop. One queue so a resync snapshot lands before the envelope that
/// triggered it. Snapshots not yet drained coalesce to the latest: see
/// `Inbox::send`.
pub enum Inbound {
    Envelope(Envelope),
    Snapshot(ProjectSnapshot),
    /// A pages-lane mutation performed by composition-root maintenance
    /// rather than a module command. The workbench mints its local envelope
    /// here so event ids and journal causality stay single-threaded.
    Pages(cv_core::events::pages::PagesEvent),
    Watch(Box<dyn WatchHandle>),
    /// The engine worker stopped this watch and released its writer seat.
    WatchStopped(SessionId),
    Degraded(DegradedReason),
    Status(StatusNotice),
    /// Durable outcome of one journaled envelope, reported by the store's
    /// commit worker rather than waited for inside `commit`.
    JournalOutcome {
        store_generation: u64,
        event_id: String,
        result: Result<(), String>,
    },
    /// Apply a composition-root prepared state transition.
    Effect(Box<dyn ShellEffect>),
}

/// What the queue carries. A snapshot waits in the `SnapshotSlot`; the
/// queue holds a marker where the first undrained one was sent.
#[allow(clippy::large_enum_variant)] // every message was an unboxed `Inbound` before the marker existed
pub(crate) enum Queued {
    Msg { seq: u64, msg: Inbound },
    Snapshot { seq: u64 },
}

impl Queued {
    pub(crate) fn seq(&self) -> u64 {
        match self {
            Self::Msg { seq, .. } | Self::Snapshot { seq } => *seq,
        }
    }
}

/// The latest snapshot not yet drained.
#[derive(Default)]
struct SnapshotSlot {
    latest: Option<ProjectSnapshot>,
    /// Set when the workbench resets or drops this queue.
    closed: bool,
}

type Slot = Arc<Mutex<SnapshotSlot>>;

fn lock(slot: &Slot) -> std::sync::MutexGuard<'_, SnapshotSlot> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

fn close(slot: &Slot) {
    let mut s = lock(slot);
    s.closed = true;
    s.latest = None;
}

/// `Send` handle onto the workbench queue: enqueue + wake the UI loop.
/// Sends after `reset_project` land nowhere (the old queue is dropped).
#[derive(Clone)]
pub struct Inbox {
    tx: Sender<Queued>,
    snapshot: Slot,
    waker: Arc<Mutex<Option<Waker>>>,
    causal: Arc<AtomicU64>,
}

impl Inbox {
    /// False once the workbench moved on (reset or dropped).
    ///
    /// A snapshot sent while an earlier one is still undrained replaces it
    /// and takes its place in the queue. Every other message is queued
    /// FIFO as sent, so their relative order is untouched, and whatever
    /// was sent after a snapshot drains after one at least that new.
    pub fn send(&self, m: Inbound) -> bool {
        self.try_send(m).is_ok()
    }

    /// Send like [`Inbox::send`], but return the message on failure. This
    /// is load-bearing for values whose drop performs cleanup: the caller
    /// can move that drop outside whatever lock it was publishing under.
    pub fn try_send(&self, m: Inbound) -> Result<(), Box<Inbound>> {
        let ok = match m {
            Inbound::Snapshot(snap) => {
                let mut slot = lock(&self.snapshot);
                if slot.closed {
                    return Err(Box::new(Inbound::Snapshot(snap)));
                }
                if slot.latest.replace(snap).is_some() {
                    // The pending marker is queued and its wake delivered.
                    return Ok(());
                }
                // Queued under the slot lock, so no other sender can fill
                // the slot and queue messages ahead of this marker.
                let seq = self.causal.fetch_add(1, Ordering::SeqCst) + 1;
                match self.tx.send(Queued::Snapshot { seq }) {
                    Ok(()) => true,
                    Err(_) => {
                        let snap = slot.latest.take().expect("stored above");
                        return Err(Box::new(Inbound::Snapshot(snap)));
                    }
                }
            }
            m => {
                let seq = self.causal.fetch_add(1, Ordering::SeqCst) + 1;
                match self.tx.send(Queued::Msg { seq, msg: m }) {
                    Ok(()) => true,
                    Err(e) => {
                        let Queued::Msg { msg, .. } = e.0 else {
                            unreachable!("watch messages are never snapshot markers")
                        };
                        return Err(Box::new(msg));
                    }
                }
            }
        };
        if ok
            && let Some(w) = self
                .waker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
        {
            w();
        }
        Ok(())
    }

    pub fn sink(&self) -> EventSink {
        let me = self.clone();
        Box::new(move |env| {
            me.send(Inbound::Envelope(env));
        })
    }
}

/// Live queue ownership for one workspace generation. Reset swaps the
/// receiver and closes the old snapshot slot so stale workers cannot write
/// into the replacement generation; the causal clock and waker survive
/// because generation-spanning outcome delivery shares them.
pub(crate) struct EventQueue {
    generation: u64,
    tx: Sender<Queued>,
    rx: Receiver<Queued>,
    causal: Arc<AtomicU64>,
    snapshot: Slot,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl EventQueue {
    pub(crate) fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            generation: 0,
            tx,
            rx,
            causal: Arc::new(AtomicU64::new(1)),
            snapshot: Slot::default(),
            waker: Arc::new(Mutex::new(None)),
        }
    }

    pub(crate) fn inbox(&self) -> Inbox {
        Inbox {
            tx: self.tx.clone(),
            snapshot: self.snapshot.clone(),
            waker: self.waker.clone(),
            causal: self.causal.clone(),
        }
    }

    pub(crate) fn set_waker(&self, w: Waker) {
        *self.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(w);
    }

    pub(crate) fn waker(&self) -> Arc<Mutex<Option<Waker>>> {
        self.waker.clone()
    }

    pub(crate) fn causal(&self) -> Arc<AtomicU64> {
        self.causal.clone()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn mint(&self) -> u64 {
        self.causal.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Shell-originated disclosures already know their causal stamp and are
    /// drained synchronously by their caller, so this does not wake again.
    pub(crate) fn send_stamped(&self, seq: u64, msg: Inbound) -> bool {
        self.tx.send(Queued::Msg { seq, msg }).is_ok()
    }

    pub(crate) fn reset(&mut self) {
        self.generation += 1;
        let (tx, rx) = channel();
        self.tx = tx;
        self.rx = rx;
        close(&self.snapshot);
        self.snapshot = Slot::default();
    }

    pub(crate) fn try_recv(&self) -> Result<Queued, TryRecvError> {
        self.rx.try_recv()
    }

    pub(crate) fn take_snapshot(&self) -> Option<ProjectSnapshot> {
        lock(&self.snapshot).latest.take()
    }

    pub(crate) fn close(&self) {
        close(&self.snapshot);
    }
}

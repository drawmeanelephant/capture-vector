//! One serialized open lane per workspace root. `open_workspace` runs its
//! blocking preparation (journal scans, SQLite opens, index rebuilds) on a
//! worker holding this lane, so two opens of the same root never compete
//! for `.cv` writer locks at the same time.
//!
//! Prepared state — open ports holding `.cv` writer locks — must not be
//! owned by the queued apply effect: an effect only drops when the UI
//! drains it, which a superseding open cannot wait for. The worker
//! therefore parks `Prepared` in the lane before sending the effect; a
//! later worker drops a superseded generation on its own thread before
//! opening its own ports.

use crate::{audit, migrate, publish};
use cv_store::docs::DiskStore;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Ports opened by a workspace-preparation worker, parked in the root's
/// lane until the matching apply effect installs them. Dropping one
/// releases its `.cv` writer locks on whichever thread drops it.
pub struct Prepared {
    /// The `Workbench::open_gen` this was prepared under.
    pub generation: u64,
    /// The owning shell's generation counter; `latest != generation` or a dead
    /// shell means this is superseded garbage any worker may drop.
    latest: Weak<AtomicU64>,
    pub research: Option<cv_notes::session::Research<cv_notes::disk::DiskPort>>,
    pub audit: Option<audit::DiskPort>,
    pub publish: publish::DiskPort,
    pub journal: Option<DiskStore>,
    pub migrate: migrate::DiskPort,
}

impl Prepared {
    pub fn new(
        generation: u64,
        latest: &Arc<AtomicU64>,
        research: Option<cv_notes::session::Research<cv_notes::disk::DiskPort>>,
        audit: Option<audit::DiskPort>,
        publish: publish::DiskPort,
        journal: Option<DiskStore>,
        migrate: migrate::DiskPort,
    ) -> Self {
        Self {
            generation,
            latest: Arc::downgrade(latest),
            research,
            audit,
            publish,
            journal,
            migrate,
        }
    }

    /// Superseded by a newer open on the owning shell, or the shell is
    /// gone and its queued effect can never apply.
    fn stale(&self) -> bool {
        self.latest
            .upgrade()
            .is_none_or(|l| l.load(Ordering::SeqCst) != self.generation)
    }
}

pub struct OpenLane {
    busy: Mutex<()>,
    prepared: Mutex<Option<Prepared>>,
}

impl OpenLane {
    /// Serialize same-root preparation; held for the whole worker run.
    pub fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.busy.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Drop a superseded parked `Prepared` so its writer locks release on
    /// this (worker) thread instead of inside an undrained effect.
    pub fn drop_stale(&self) {
        let stale = self
            .prepared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take_if(|p: &mut Prepared| p.stale());
        drop(stale);
    }

    /// Park the prepared ports for the effect to claim.
    pub fn park(&self, p: Prepared) {
        *self.prepared.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
    }

    /// Claim the parked ports for `generation`. A mismatched or superseded park
    /// is dropped here (the apply runs on the UI thread, where the drops
    /// are cheap closes) and counts as nothing to install.
    pub fn take(&self, generation: u64) -> Option<Prepared> {
        let mut slot = self.prepared.lock().unwrap_or_else(|e| e.into_inner());
        match slot.take() {
            Some(p) if p.generation == generation && !p.stale() => Some(p),
            _ => None,
        }
    }
}

/// The lane for `root`, creating it on first use. Roots are already
/// normalized by `workspace::normalize`, so the path key is canonical.
pub fn for_root(root: &Path) -> Arc<OpenLane> {
    static LANES: OnceLock<Mutex<BTreeMap<PathBuf, Arc<OpenLane>>>> = OnceLock::new();
    LANES
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(root.to_path_buf())
        .or_insert_with(|| {
            Arc::new(OpenLane {
                busy: Mutex::new(()),
                prepared: Mutex::new(None),
            })
        })
        .clone()
}

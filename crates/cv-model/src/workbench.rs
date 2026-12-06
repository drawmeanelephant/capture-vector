//! Workbench — the shell's whole state (the rune `S`), pure and testable.
//! Canary pipeline: engine `EventSink` → channel → `drain` (on wake) →
//! commit (dedupe by event id, journal to the `Store` port, cascade,
//! module ingest) → redraw.

use crate::adoption::AdoptionJob;
use crate::app_state::AppState;
use crate::cascade;
use crate::command::{Intent, Palette};
use crate::dialog::{Dialogs, PickPurpose, SecretPort};
use crate::module::{Link, ProjectSnapshot, Registry};
use crate::new_workspace::{self, Archetypes, Notices, ShellNotice};
use crate::panes::{PaneLayout, PaneMetrics};
use crate::status::{StatusKind, StatusNotice, StatusOperation, StatusOperationScope};
use crate::theme::{Mode, Theme};
use crate::windows::{CloseOutcome, PRIMARY, WindowId, Windows};
mod commands;
mod delivery;
mod disclosure;
mod event_journal;
mod input;
mod navigation;
mod outcome_retention;
mod outcome_router;
mod shell_chrome;
mod status_ops;
mod viewport;
mod workspace_session;
use cv_core::engine::{CancelToken, EventSink, WatchHandle};
use cv_core::events::AppEvent;
use cv_core::events::Envelope;
use cv_core::events::shell::{DegradedReason, ShellEvent};
use cv_core::store::Store;
use delivery::{EventQueue, Queued};
pub use delivery::{Inbound, Inbox, Waker};
pub use disclosure::ValueExpansionKey;
use event_journal::{CommitKind, EventJournal, JournalOutcomeState};
use input::PrimaryHold;
pub use input::{KeyInput, KeyPress, Modifiers, PrimaryKey, ShellRequest};
use outcome_retention::{MAX_PENDING_OUTCOME_BYTES, MAX_PENDING_OUTCOMES};
use outcome_router::OutcomeRouter;
pub use outcome_router::OutcomeSink;
use shell_chrome::ShellChromeState;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{Receiver, Sender, channel};
use workspace_session::WorkspaceSession;

pub const JOURNAL: &str = "shell.journal";

/// A composition-root effect applied to the shell on the UI loop. The
/// effect is carried as a message so expensive preparation can happen on a
/// worker while the state mutation itself remains single-threaded.
pub trait ShellEffect: Send {
    fn apply(self: Box<Self>, wb: &mut Workbench);
}

/// Type-erased composition-root effect. Constructing the closure does no
/// UI mutation; applying it once on the UI loop does.
pub struct FnEffect<F: FnOnce(&mut Workbench) + Send> {
    f: Option<F>,
}

impl<F: FnOnce(&mut Workbench) + Send> FnEffect<F> {
    pub fn new(f: F) -> Self {
        Self { f: Some(f) }
    }
}

impl<F: FnOnce(&mut Workbench) + Send> ShellEffect for FnEffect<F> {
    fn apply(mut self: Box<Self>, wb: &mut Workbench) {
        if let Some(f) = self.f.take() {
            f(wb);
        }
    }
}

pub struct Workbench {
    pub app: AppState,
    pub theme: Theme,
    pub registry: Registry,
    pub active: usize,
    /// Per-module nav selection, indexed like `registry`.
    pub nav: Vec<Option<String>>,
    pub windows: Windows,
    /// User-adjustable shell pane widths and their active drag state.
    pub panes: PaneLayout,
    list_revision: u64,
    pub palette: Palette,
    pub(crate) primary_hold: PrimaryHold,
    /// The open modal dialog and the ones queued behind it.
    pub dialogs: Dialogs,
    pub inspector_open: bool,
    /// Inspector sections whose open state the user flipped from the
    /// default (open when it has items), by title.
    pub sections_flipped: BTreeSet<String>,
    /// Inspector values the user expanded inline, scoped by workspace,
    /// module, mailbox, row and stable noun evidence so one record's
    /// expansion never leaks into another's. Long values (paths, argv,
    /// hashes) truncate in the pane's width; expansion is how their full
    /// text shows without leaving the app.
    values_expanded: BTreeSet<ValueExpansionKey>,
    /// Shows the window bookkeeping (dirty state per window) in the
    /// inspector; a debugging aid, off by default.
    pub debug_windows: bool,
    /// Status text, toast lifetime, and causal operation chrome.
    pub chrome: ShellChromeState,
    /// Open workspace identity and owned live resources.
    pub session: WorkspaceSession,
    /// Pending requests for the windowing layer; drained by its poll.
    pub requests: Vec<ShellRequest>,
    /// What New workspace offers, or why it is unavailable.
    pub archetypes: Result<Archetypes, String>,
    /// New workspace's default location while no workspace is open.
    pub new_parent: Option<PathBuf>,
    /// Cancellation for the one workspace creation progress dialog.
    pub(crate) create_cancel: Option<CancelToken>,
    /// Causal status identity paired with `create_cancel`.
    pub(crate) create_status_operation: Option<StatusOperation>,
    notice_tx: Sender<ShellNotice>,
    notice_rx: Receiver<ShellNotice>,
    outcomes: OutcomeRouter,
    journal: EventJournal,
    events: EventQueue,
}

impl Workbench {
    pub fn new(registry: Registry) -> Self {
        let (notice_tx, notice_rx) = channel();
        let nav = registry
            .iter()
            .map(|m| m.nav().items.first().map(|i| i.key.clone()))
            .collect();
        let theme = Theme::dark();
        let panes = PaneLayout::new(PaneMetrics::from_spacing(&theme.spacing));
        Self {
            app: AppState::default(),
            theme,
            panes,
            registry,
            active: 0,
            nav,
            windows: Windows::new(),
            list_revision: 0,
            palette: Palette::default(),
            primary_hold: PrimaryHold::default(),
            dialogs: Dialogs::default(),
            inspector_open: true,
            sections_flipped: BTreeSet::new(),
            values_expanded: BTreeSet::new(),
            debug_windows: false,
            chrome: ShellChromeState::new(),
            session: WorkspaceSession::new(),
            requests: Vec::new(),
            archetypes: Err(new_workspace::LOCATING.into()),
            new_parent: None,
            create_cancel: None,
            create_status_operation: None,
            notice_tx,
            notice_rx,
            outcomes: OutcomeRouter::new(),
            journal: EventJournal::new(),
            events: EventQueue::new(),
        }
    }

    /// Mint the next `open_workspace` generation. The caller thread bumps
    /// it before spawning the preparation worker; a prepared-but-unapplied
    /// older generation drops rather than overwriting a newer open.
    pub fn next_open_gen(&self) -> u64 {
        self.session.next_open_gen()
    }

    /// Whether `generation` is still the newest open request on this shell.
    pub fn open_current(&self, generation: u64) -> bool {
        self.session.open_current(generation)
    }

    /// The counter a preparation worker or parked-state staleness check
    /// reads; `open_current` is the same predicate on the shell side.
    pub fn open_gen_shared(&self) -> Arc<AtomicU64> {
        self.session.open_gen_shared()
    }

    pub fn with_store(mut self, store: Box<dyn Store>) -> Self {
        self.install_store(store);
        self
    }

    /// Swap the `Store` port: the composition root binds the on-disk
    /// store when a workspace opens and drops it back to an ephemeral
    /// one for fixture sessions, so journaled evidence is never
    /// attributed to the wrong project.
    pub fn set_store(&mut self, store: Box<dyn Store>) {
        self.install_store(store);
    }

    /// Install a store generation. Shell event sessions are collision-safe
    /// rather than recovered by scanning the journal on the UI thread, so
    /// installing a store is pure ownership transfer. Late outcomes from
    /// the previous generation are ignored.
    fn install_store(&mut self, store: Box<dyn Store>) {
        self.journal.install_store();
        self.session.install_store(store);
    }

    /// Where `Secret` dialogs store what was typed.
    pub fn with_secrets(mut self, secrets: Box<dyn SecretPort>) -> Self {
        self.session.secrets = Some(secrets);
        self
    }

    pub fn set_waker(&mut self, w: Waker) {
        self.events.set_waker(w);
    }

    pub fn attach_watch(&mut self, h: Box<dyn WatchHandle>) {
        self.session.attach_watch(h);
    }

    pub fn stop_watch(&mut self) {
        self.session.stop_watch();
    }

    /// An `EventSink` for the engine port: enqueue + wake the UI loop.
    pub fn sink(&self) -> EventSink {
        self.inbox().sink()
    }

    /// Where shell-level workers report; survives `reset_project`.
    pub fn notices(&self) -> Notices {
        Notices {
            tx: self.notice_tx.clone(),
            waker: self.events.waker(),
        }
    }

    /// Generation-spanning terminal outcome queue for workspace-stable workers.
    pub fn outcome_sink(&self) -> OutcomeSink {
        self.outcomes
            .sink(self.events.waker(), self.events.causal())
    }

    pub fn inbox(&self) -> Inbox {
        self.events.inbox()
    }

    /// Classification of the current status line.
    pub fn status_kind(&self) -> Option<StatusKind> {
        self.chrome.status_kind()
    }

    /// The open workspace's display name for shell chrome (status bar,
    /// window title): the root folder's last component, or the whole path
    /// for roots with no file-name component (`/`, `C:\`). `None` while
    /// no workspace is open.
    pub fn workspace_name(&self) -> Option<String> {
        self.session.workspace_name()
    }

    /// Swap in a fresh project: stop the watch, drop the old queue (late
    /// sends from the previous workspace's threads go nowhere) and
    /// rebuild module state. Theme, windows, waker and store survive.
    pub fn reset_project(&mut self, registry: Registry) {
        self.stop_watch();
        // Workspace-generation operations cannot complete into the replacement
        // generation. Shell-scoped operations (creation/adoption) remain causal.
        self.chrome.retire_workspace_operations();
        self.events.reset();
        self.nav = registry
            .iter()
            .map(|m| m.nav().items.first().map(|i| i.key.clone()))
            .collect();
        self.registry = registry;
        self.active = 0;
        self.app = AppState::default();
        self.session.workspace_opened_empty = false;
        self.journal.reset();
        self.sections_flipped.clear();
        self.values_expanded.clear();
        self.palette = Palette::default();
        // Degraded identity evidence belongs to the workspace, not one
        // module generation; disclose it afresh after each rebuild so the
        // persistent degraded channel in the new AppState represents it.
        self.outcomes.reset_workspace_evidence();
        // Their askers were just replaced.
        self.dialogs.clear();
        self.bump_list_revision();
    }

    /// Drain pending envelopes. Returns true when visible state changed.
    pub fn drain(&mut self) -> bool {
        enum Item {
            Inbox { q: Queued, generation: u64 },
            Outcome(Envelope),
        }

        let mut changed = false;
        while let Ok(n) = self.notice_rx.try_recv() {
            self.notice(n);
            changed = true;
        }

        // Live and generation-spanning outcome paths share one logical
        // enqueue clock. Merge by that sequence rather than applying a fixed
        // queue-first/live-first policy: either side may be causally first,
        // and the sequence is the data that says which. Foreign outcomes
        // stay held for their owning workspace instead of entering the merge.
        let routed = self.outcomes.route(self.session.workspace_key.as_ref());
        let mut ordered: Vec<(u64, Item)> = Vec::new();
        for (seq, env) in routed.ready {
            ordered.push((seq, Item::Outcome(env)));
        }
        let mut disclosures = Vec::new();
        let mut identity_degraded = None;
        if let Some((path, error)) = routed.identity_degraded {
            disclosures.push(format!(
                "workspace instance evidence for {path} is unusable; held outcomes stay unowned: {error}"
            ));
            let seq = self.events.mint();
            identity_degraded = self
                .degraded_envelope(DegradedReason::StoreCorrupt)
                .map(|env| (seq, env));
        }
        if routed.evicted > 0 {
            let evicted = routed.evicted;
            disclosures.push(format!(
                "discarded {evicted} held outcome(s): retention is bounded to {MAX_PENDING_OUTCOMES} outcomes or {MAX_PENDING_OUTCOME_BYTES} bytes"
            ));
        }
        // A store that answers its reply synchronously (StubStore,
        // EphemeralStore) enqueues JournalOutcome mid-drain; collect until
        // the queue is actually empty so one drain settles the whole
        // causal chain. Later-arriving outcomes simply drain next wake.
        loop {
            let generation = self.events.generation();
            while let Ok(q) = self.events.try_recv() {
                ordered.push((q.seq(), Item::Inbox { q, generation }));
            }
            if ordered.is_empty() {
                break;
            }
            ordered.sort_by_key(|(seq, _)| *seq);

            for (seq, item) in ordered.drain(..) {
                match item {
                    Item::Outcome(env) => changed |= self.commit(&env, seq),
                    Item::Inbox { q, generation } => {
                        if generation != self.events.generation() {
                            continue;
                        }
                        let m = match q {
                            Queued::Msg { msg, .. } => msg,
                            Queued::Snapshot { .. } => match self.events.take_snapshot() {
                                Some(snap) => Inbound::Snapshot(snap),
                                None => continue,
                            },
                        };
                        changed |= match m {
                            Inbound::Envelope(env) => self.commit(&env, seq),
                            Inbound::Snapshot(snap) => self.load_snapshot(&snap),
                            Inbound::Pages(ev) => match self.local_envelope(AppEvent::Pages(ev)) {
                                Some(env) => self.commit(&env, seq),
                                None => false,
                            },
                            Inbound::Watch(h) => {
                                self.stop_watch();
                                self.session.replace_watch(h);
                                false
                            }
                            Inbound::WatchStopped(session) => {
                                self.session.clear_watch_if(&session);
                                false
                            }
                            Inbound::Degraded(reason) => match self.degraded_envelope(reason) {
                                Some(env) => self.commit(&env, seq),
                                None => false,
                            },
                            Inbound::Status(s) => self.set_status_notice(s),
                            Inbound::JournalOutcome {
                                store_generation,
                                event_id,
                                result,
                            } => self.journal_outcome(store_generation, event_id, result),
                            Inbound::Effect(effect) => {
                                effect.apply(self);
                                self.bump_list_revision();
                                self.reclamp_rows();
                                true
                            }
                        };
                    }
                }
            }
        }
        if let Some((seq, env)) = identity_degraded {
            changed |= self.commit(&env, seq);
        }
        if !disclosures.is_empty() {
            changed |= self.outcome_status(disclosures.join(" · "));
        }
        changed
    }

    fn journal(&mut self, env: &Envelope) {
        let Some(store) = self.session.store() else {
            return;
        };
        let outcome_inbox = self.inbox();
        self.journal.write(env, store, outcome_inbox);
    }

    fn journal_outcome(
        &mut self,
        store_generation: u64,
        event_id: String,
        result: Result<(), String>,
    ) -> bool {
        match self.journal.finish(store_generation, &event_id, result) {
            JournalOutcomeState::Ignored => false,
            JournalOutcomeState::Durable => true,
            JournalOutcomeState::Failed => {
                self.app.degraded = Some(DegradedReason::StoreCorrupt);
                true
            }
        }
    }

    /// Durable journal writes whose outcomes have not reached the shell.
    /// Tests and Doctor evidence use this as a quiescence signal; production
    /// rendering must not wait for it to become zero.
    pub fn journal_pending(&self) -> usize {
        self.journal.pending_len()
    }

    fn commit(&mut self, env: &Envelope, causal: u64) -> bool {
        match self.journal.classify(env) {
            CommitKind::Duplicate { retry_journal } => {
                if retry_journal {
                    self.journal(env);
                }
                return false;
            }
            CommitKind::New => self.journal(env),
        }
        let mut changed = cascade::dispatch(&mut self.app, env);
        let mut owed = Vec::new();
        for entry in self.registry.entries_mut() {
            if let Some(port) = entry.event_ingest() {
                changed |= port.ingest_stamped(env, causal);
                owed.extend(port.take_owed());
            }
        }
        for it in owed {
            self.apply(it);
        }
        self.bump_list_revision();
        self.reclamp_rows();
        changed
    }

    /// Fan a project snapshot out to every module (snapshot resync).
    pub fn load_snapshot(&mut self, snap: &ProjectSnapshot) -> bool {
        self.app.snapshot_epoch = snap.epoch;
        let mut changed = self.app.graph.update(snap.ir_graph.clone()).changed;
        let mut owed = Vec::new();
        for entry in self.registry.entries_mut() {
            if let Some(port) = entry.snapshot_load() {
                changed |= port.load(snap);
                owed.extend(port.take_owed());
            }
        }
        self.bump_list_revision();
        self.reclamp_rows();
        for it in owed {
            self.apply(it);
        }
        changed
    }

    /// The row's click-through link, offered only when its target exists.
    pub fn link_for(&self, key: &str) -> Option<Link> {
        let l = self
            .registry
            .entry(self.active)?
            .row_references()?
            .link(key)?;
        let target = self.registry.entry(self.registry.index_of(l.module)?)?;
        // Row-reference absence preserves the legacy universal-trait default:
        // a lane that never opted into reference logic contains its rows.
        let contained = target
            .row_references()
            .map(|port| port.contains(&l.key))
            .unwrap_or(true);
        contained.then_some(l)
    }

    /// Follow the selected row's click-through link, if any.
    pub fn follow_link(&mut self) {
        let link = self.selected_key().and_then(|k| self.link_for(k));
        match link {
            Some(l) => self.apply(Intent::Reveal {
                module: l.module.to_string(),
                key: l.key,
                nav: l.nav.map(str::to_string),
            }),
            None => {
                self.outcome_status("nothing to open");
            }
        }
    }

    /// Disclose a degraded state through the same commit path as engine events.
    pub fn disclose(&mut self, reason: DegradedReason) {
        let Some(env) = self.degraded_envelope(reason) else {
            return;
        };
        let seq = self.events.mint();
        let _ = self.events.send_stamped(seq, Inbound::Envelope(env));
        self.drain();
    }

    /// Journal one local shell fact through the normal sequenced commit path.
    /// Long-running workers report on shell notices; recording here keeps the
    /// journal owned by the UI-loop store actor rather than letting workers
    /// write `.cv` shell evidence directly.
    pub fn record_shell_event(&mut self, event: ShellEvent) {
        let Some(env) = self.local_envelope(AppEvent::Shell(event)) else {
            return;
        };
        let seq = self.events.mint();
        let _ = self.events.send_stamped(seq, Inbound::Envelope(env));
        self.drain();
    }

    fn local_envelope(&mut self, payload: AppEvent) -> Option<Envelope> {
        match self
            .journal
            .local_envelope(self.app.snapshot_epoch, payload)
        {
            Ok(env) => Some(env),
            Err(()) => {
                self.app.degraded = Some(DegradedReason::StoreCorrupt);
                self.chrome.status = "local shell event sequence is exhausted; reopen the workspace to start a fresh session without reusing event keys".into();
                None
            }
        }
    }

    fn degraded_envelope(&mut self, reason: DegradedReason) -> Option<Envelope> {
        self.local_envelope(AppEvent::Shell(ShellEvent::Degraded { reason }))
    }

    // ---- theme ----

    pub fn set_mode(&mut self, mode: Mode) {
        self.rebuild_theme(mode, self.theme.motion.reduced);
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.rebuild_theme(self.theme.mode, reduced);
    }

    /// Opt in to (or out of) the signature effects; kept across toggles.
    pub fn set_effects(&mut self, on: bool) {
        self.theme.effects = on;
    }

    fn rebuild_theme(&mut self, mode: Mode, reduced: bool) {
        let effects = self.theme.effects;
        self.theme = Theme::for_mode(mode, reduced);
        self.theme.effects = effects;
    }

    pub fn apply(&mut self, intent: Intent) {
        match intent {
            Intent::Degrade(reason) => self.disclose(reason),
            Intent::Pages(ev) => {
                if let Some(env) = self.local_envelope(AppEvent::Pages(ev)) {
                    let causal = self.events.mint();
                    self.commit(&env, causal);
                }
            }
            Intent::Recover => self.app.degraded = None,
            Intent::Outcome(s) => {
                self.outcome_status(s);
            }
            Intent::Progress(s) => {
                self.progress_status(s);
            }
            Intent::Bookkeeping(s) => {
                self.bookkeeping_status(s);
            }
            Intent::EngineEvidence(s) => {
                self.evidence_status(s);
            }
            Intent::BeginStatusOperation { operation, scope } => {
                self.register_status_operation(operation, scope);
            }
            Intent::Status(notice) => {
                self.set_status_notice(notice);
            }
            Intent::RebuildIndexes => match self.session.workspace.clone() {
                Some(root) => {
                    self.session.index_rebuild_requested = true;
                    self.requests.push(ShellRequest::OpenWorkspace(root));
                }
                None => {
                    self.outcome_status("no workspace open; nothing to rebuild");
                }
            },
            Intent::MarkDirty => self.windows.set_dirty(PRIMARY, true),
            Intent::Copy(text) => self.requests.push(ShellRequest::Copy(text)),
            Intent::OpenUrl(url) => self.requests.push(ShellRequest::OpenUrl(url)),
            Intent::EditWorkspacePath(path) => {
                self.requests.push(ShellRequest::EditWorkspacePath(path));
            }
            Intent::OpenCompanion { key } => {
                let Some(entry) = self.registry.entry(self.active) else {
                    return;
                };
                // Only a workspace's pages are edited: the fixture demo
                // reads the checkout's own corpora.
                if let Some(page) = entry
                    .row_references()
                    .and_then(|port| port.source(&key))
                    .filter(|_| self.session.workspace.is_some())
                {
                    self.requests.push(ShellRequest::EditPage(page));
                    return;
                }
                let module = entry.module();
                let title = module.reading(&key).title;
                let module_id = module.spec().id;
                self.windows.open_companion(module_id, &key, &title);
                self.bookkeeping_status(format!("companion: {title}"));
            }
            Intent::Reveal { module, key, nav } => {
                let Some(i) = self.registry.index_of(&module) else {
                    self.outcome_status(format!("no module {module}"));
                    return;
                };
                self.activate(i);
                let items = self
                    .registry
                    .get(i)
                    .map(|m| m.nav().items)
                    .unwrap_or_default();
                let chosen = nav
                    .filter(|wanted| items.iter().any(|item| &item.key == wanted))
                    .or_else(|| items.first().map(|item| item.key.clone()));
                if let Some(nav) = chosen {
                    self.set_nav(&nav);
                }
                self.select_key(&key);
                if self.selected_key() != Some(key.as_str()) {
                    self.outcome_status(format!("{key} is not in {module}"));
                }
            }
            Intent::Dialog(spec) => self.dialogs.push(*spec),
            Intent::CloseDialog(id) => self.dialogs.close(&id),
            Intent::Pick { id, pick } => self.requests.push(crate::dialog::pick_request(
                pick,
                PickPurpose::Command(id),
                None,
            )),
            Intent::PrepareAdoptNew {
                run_id,
                suggested_archetype,
            } => self.adopt_new_workspace(&run_id, suggested_archetype.as_deref()),
            Intent::AdoptRun(request) => match self.session.workspace.clone() {
                Some(source_root) => {
                    let (cancel, operation) = match &request.target {
                        crate::adoption::AdoptionTarget::NewWorkspace(creation) => {
                            (creation.cancel.clone(), creation.operation)
                        }
                        crate::adoption::AdoptionTarget::ExistingWorkspace { .. }
                        | crate::adoption::AdoptionTarget::ExistingWorkspaceInPlace => {
                            (CancelToken::new(), StatusOperation::mint())
                        }
                    };
                    self.register_status_operation(operation, StatusOperationScope::Shell);
                    self.requests.push(ShellRequest::AdoptRun(AdoptionJob {
                        source_root,
                        request,
                        cancel,
                        operation,
                    }));
                }
                None => {
                    self.outcome_status("open the workspace that owns this import run first");
                }
            },
            Intent::RunImport(mut job) => {
                if job.workspace.as_os_str().is_empty() {
                    let Some(root) = self.session.workspace.clone() else {
                        self.outcome_status("no workspace open; the import cannot start");
                        return;
                    };
                    job.workspace = root;
                }
                self.register_status_operation(job.operation, StatusOperationScope::Workspace);
                self.requests.push(ShellRequest::RunImport(job));
            }
            Intent::RunContentAudit(mut job) => {
                if job.workspace.as_os_str().is_empty() {
                    let Some(root) = self.session.workspace.clone() else {
                        self.outcome_status("no workspace open; the content audit cannot start");
                        return;
                    };
                    job.workspace = root;
                }
                self.register_status_operation(job.operation, StatusOperationScope::Workspace);
                self.requests.push(ShellRequest::RunContentAudit(job));
            }
        }
    }

    /// Show the Doctor with its first row selected, so the reading pane
    /// opens on the engine verdict.
    pub fn open_doctor(&mut self) {
        match self.registry.index_of(crate::modules::doctor::ID) {
            Some(i) => {
                self.activate(i);
                if self.selected_key().is_none() {
                    self.select_row(0);
                }
            }
            None => {
                self.outcome_status("Doctor is not registered in this build");
            }
        }
    }

    pub fn close_window(&mut self, id: WindowId, force: bool) -> CloseOutcome {
        let out = self.windows.close(id, force);
        if let CloseOutcome::NeedsConfirm(ws) = &out {
            self.outcome_status(format!("{} window(s) have unsaved changes", ws.len()));
        }
        out
    }
}

impl Drop for Workbench {
    fn drop(&mut self) {
        self.events.close();
        self.stop_watch();
    }
}

#[cfg(test)]
mod tests;

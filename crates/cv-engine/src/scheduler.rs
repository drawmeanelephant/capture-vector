//! `EngineScheduler` — one per workspace. Mutating verbs are serialized,
//! read-only verbs run in parallel, at most one watch session exists, and
//! a live watch holds the HTML output (`dist/`) writer seat: a build that
//! would write there either stops the watch first or is redirected to a
//! separate `--html-dir`, per `SeatPolicy`. A verb with its own output
//! dir (IR mode, `--out`) runs beside the watch, and is refused if that
//! dir is or nests with the seat.

use crate::EngineError;
use crate::verbs::{flag_value, is_mutating, own_out_dir, writes_html};
use cv_core::engine::{
    CancelToken, Engine, EventSink, ExitClass, Fingerprint, MoveOutcome, NostrSignOutput,
    PageDraft, PageMove, RemoveOutcome, Verb, WatchHandle, WriteOutcome,
};
use cv_core::events::{EventId, SessionId};
use cv_core::rules::ArtifactSet;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// Lock poisoning is tolerated here deliberately: this lock serializes
/// access — it does not guard invariants a panic could violate. The
/// state inside (session ids, seat bookkeeping) is plain data whose
/// writes complete or don't run at all, and the filesystem truth a
/// panicking mutation batch might strand is recovered by the adoption
/// journal, not by this lock. Refusing all future access because one
/// batch panicked would brick the workspace for no consistency gain.
fn write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

fn read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn mutex<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeatPolicy {
    /// Stop the live watch before an HTML-writing verb; the caller
    /// restarts it (with a fresh sink) when it wants to.
    StopWatch,
    /// Leave the watch running; redirect the build to
    /// `<base>/<n>` (workspace-relative, as Boris requires).
    SeparateOutDir(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub exit: ExitClass,
    /// The watch session this run stopped, if any.
    pub stopped_watch: Option<SessionId>,
    /// Where a build wrote instead of the seat: its own output dir, or
    /// the isolated dir it was redirected to.
    pub out_dir: Option<String>,
}

/// Outcome of a fatal-watch diagnostic build. Unlike ordinary builds,
/// recovery never stops the watch currently occupying the output seat:
/// that watch is necessarily a replacement, not the fatal session whose
/// recovery was already retired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryBuild {
    /// The diagnostic ran while no watch owned the output seat.
    Ran(ExitClass),
    /// A replacement watch was already installed; recovery is abandoned.
    WatchReplaced(SessionId),
}

/// Is `dir` a workspace-relative path that neither is, contains, nor
/// sits inside `seat`? Components compare case-insensitively, since
/// `Dist` is `dist` on the default macOS and Windows file systems.
fn clear_of_seat(dir: &str, seat: &str) -> bool {
    fn parts(p: &str) -> Option<Vec<String>> {
        Path::new(p)
            .components()
            .filter(|c| *c != Component::CurDir)
            .map(|c| match c {
                Component::Normal(n) => Some(n.to_string_lossy().to_lowercase()),
                _ => None,
            })
            .collect()
    }
    let Some(dir) = parts(dir).filter(|parts| !parts.is_empty()) else {
        return false;
    };
    let Ok(suffixes) = crate::engine::transient_suffixes("html") else {
        return false;
    };
    let mut seats = std::iter::once(seat.to_owned())
        .chain(suffixes.iter().map(|suffix| format!("{seat}{suffix}")));
    seats.all(|seat| {
        parts(&seat).is_some_and(|seat| !dir.starts_with(&seat) && !seat.starts_with(&dir))
    })
}

/// Result of an atomic watch start/publication attempt. `artifact` is
/// whatever the publication closure chose to return; it is handed back so
/// a rejected publication object can be dropped after the scheduler
/// writer lock and watch-slot mutex have been released.
pub struct PublicationOutcome<P> {
    pub result: cv_core::Result<Option<SessionId>>,
    pub artifact: Option<P>,
}

pub struct EngineScheduler<E: Engine + Sync> {
    /// Current engine incarnation. The scheduler — especially `rw` — is
    /// the workspace's durable mutation identity; the engine behind it may
    /// be refreshed when a workspace is reopened with changed config.
    engine: RwLock<Arc<E>>,
    /// Last gate/probe outcome for the installed incarnation. This is
    /// evidence state owned by the serialization identity, never a
    /// re-probe: a failed refresh closes every engine route until a later
    /// serialized refresh succeeds.
    readiness: RwLock<Result<(), String>>,
    policy: SeatPolicy,
    /// The HTML output tree a live watch writes (Boris default `dist`).
    seat: RwLock<String>,
    rw: RwLock<()>,
    watch: Mutex<Option<Box<dyn WatchHandle>>>,
    isolated: AtomicU64,
}

impl<E: Engine + Sync> EngineScheduler<E> {
    pub fn new(engine: Arc<E>, policy: SeatPolicy) -> Self {
        Self {
            engine: RwLock::new(engine),
            readiness: RwLock::new(Ok(())),
            policy,
            seat: RwLock::new("dist".into()),
            rw: RwLock::new(()),
            watch: Mutex::new(None),
            isolated: AtomicU64::new(0),
        }
    }

    /// Name the watch's HTML output tree when it is not `dist`.
    pub fn with_seat(self, html_dir: impl Into<String>) -> Self {
        *write(&self.seat) = html_dir.into();
        self
    }

    /// The current engine incarnation. Callers needing stable identity
    /// must go through a serialized scheduler operation; this snapshot is
    /// for read-only metadata/delivery wiring and may be superseded by a
    /// later config refresh.
    pub fn engine(&self) -> Arc<E> {
        read(&self.engine).clone()
    }

    /// Readiness evidence for the current scheduler identity. `Err` means
    /// the latest serialized refresh failed; operations must refuse even
    /// though the previous engine object is still retained for identity.
    pub fn readiness(&self) -> Result<(), String> {
        read(&self.readiness).clone()
    }

    fn ready(&self) -> cv_core::Result<()> {
        self.readiness().map_err(|e| {
            EngineError::Refused(format!(
                "the workspace engine is not ready after its latest refresh: {e}"
            ))
            .into()
        })
    }

    /// Construct and install a refreshed engine as one serialized mutation.
    /// Unlike constructing first and swapping later, there is no gap in
    /// which another batch can use the old incarnation while the probe's
    /// write-capability evidence is already being created; the old-config
    /// watch is stopped before the constructor can touch the input tree.
    /// A constructor error leaves the old engine installed and disclosed
    /// to the caller, with the watch stopped as reopen's restart contract.
    pub fn replace_engine_with<X: std::fmt::Display>(
        &self,
        make: impl FnOnce() -> Result<(Arc<E>, String), X>,
    ) -> Result<Arc<E>, X> {
        self.replace_engine_with_admission(make, || true)
            .map(|engine| engine.expect("unconditional admission installs"))
    }

    /// Construct and install a refreshed engine only when `admission` still
    /// accepts the worker inside the serialized writer critical section.
    /// `Ok(None)` means the worker was stale before it touched the watch
    /// seat or engine incarnation. Checking here rather than before locking
    /// linearizes admission with every other scheduler mutation.
    pub fn replace_engine_with_admission<X: std::fmt::Display>(
        &self,
        make: impl FnOnce() -> Result<(Arc<E>, String), X>,
        admission: impl FnOnce() -> bool,
    ) -> Result<Option<Arc<E>>, X> {
        let _w = write(&self.rw);
        if !admission() {
            return Ok(None);
        }
        self.stop_watch();
        match make() {
            Ok((engine, html_dir)) => {
                *write(&self.engine) = engine.clone();
                *write(&self.seat) = html_dir;
                *write(&self.readiness) = Ok(());
                Ok(Some(engine))
            }
            Err(e) => {
                *write(&self.readiness) = Err(e.to_string());
                Err(e)
            }
        }
    }

    fn seat(&self) -> String {
        read(&self.seat).clone()
    }

    pub fn watch_session(&self) -> Option<SessionId> {
        self.watch
            .lock()
            .unwrap()
            .as_ref()
            .map(|w| w.session().clone())
    }

    /// Start the single watch session. Takes the writer lock so it never
    /// races an in-flight build for `dist/`.
    pub fn start_watch(&self, sink: EventSink) -> cv_core::Result<SessionId> {
        self.start_watch_with_publication(sink, |_| (true, ()))
            .result
            .map(|session| session.expect("an accepted start publishes"))
    }

    /// Start a watch only if its owner can publish the session handle. The
    /// publication decision is made while both the scheduler writer and the
    /// watch-slot mutex are held. An unpublished child is stopped completely
    /// before either lock is released, so it is never observable as an
    /// already-live session and cannot consume a concurrent boot's start.
    /// `Ok(None)` means the engine start succeeded but publication refused
    /// it (normally because the shell generation is dead); `Ok(Some)` means
    /// the slot contains a published session.
    ///
    /// The closure returns `(accepted, artifact)`. The artifact is carried
    /// out of the critical section untouched: if it owns a publication
    /// message whose drop can acquire scheduler/watch locks, the caller can
    /// drop that message only after this method has returned. Never drop
    /// such an object inside the closure itself.
    pub fn start_watch_with_publication<P>(
        &self,
        sink: EventSink,
        publish: impl FnOnce(&SessionId) -> (bool, P),
    ) -> PublicationOutcome<P> {
        let early = |result| PublicationOutcome {
            result,
            artifact: None,
        };
        let _w = write(&self.rw);
        if let Err(e) = self.ready() {
            return early(Err(e));
        }
        let mut slot = mutex(&self.watch);
        if slot.is_some() {
            return early(Err(crate::EngineError::WatchAlreadyLive.into()));
        }
        let engine = self.engine();
        let mut h = match engine.watch(sink) {
            Ok(h) => h,
            Err(e) => return early(Err(e)),
        };
        let id = h.session().clone();
        let (accepted, artifact) = publish(&id);
        let result = if accepted {
            *slot = Some(h);
            Ok(Some(id))
        } else {
            h.stop();
            Ok(None)
        };
        PublicationOutcome {
            result,
            artifact: Some(artifact),
        }
    }

    /// Stop the current watch atomically with respect to the slot. The
    /// handle remains occupied while its process tree is killed and its
    /// pump joined; only then may observers see the slot as empty. This
    /// closes the half-stopped window in which a start could lose to the
    /// engine incarnation's still-live watch bit.
    pub fn stop_watch(&self) -> Option<SessionId> {
        let mut slot = mutex(&self.watch);
        let h = slot.as_mut()?;
        let session = h.session().clone();
        h.stop();
        *slot = None;
        Some(session)
    }

    /// Stop the watch only while it is still `session`: a handle that
    /// outlived its session must not stop the watch that replaced it.
    /// Like `stop_watch`, the slot is not released until the process stop
    /// has converged.
    pub fn stop_watch_session(&self, session: &SessionId) -> bool {
        let mut slot = mutex(&self.watch);
        if slot.as_ref().is_none_or(|w| w.session() != session) {
            return false;
        }
        let h = slot.as_mut().expect("checked above");
        h.stop();
        *slot = None;
        true
    }

    pub fn run(&self, verb: &Verb, sink: EventSink) -> cv_core::Result<RunReport> {
        self.run_caused(verb, sink, None)
    }

    pub fn run_caused(
        &self,
        verb: &Verb,
        sink: EventSink,
        cause: Option<&EventId>,
    ) -> cv_core::Result<RunReport> {
        self.dispatch(verb, |e, v| e.run_caused(v, sink, cause))
    }

    /// A user-requested run (`Engine::run_reported`) under the same seat
    /// rules as `run`: a build stops the watch or is redirected.
    pub fn run_reported(
        &self,
        verb: &Verb,
        sink: EventSink,
        cancel: &CancelToken,
    ) -> cv_core::Result<RunReport> {
        self.dispatch(verb, |e, v| e.run_reported(v, sink, cancel))
    }

    /// A user-requested run admitted by a caller-owned generation/ownership
    /// rule. Admission is evaluated after the scheduler serialization lock
    /// is acquired and before seat policy can stop or redirect the watch;
    /// `Ok(None)` means a stale worker was refused without a scheduler-side
    /// effect.
    pub fn run_reported_admission(
        &self,
        verb: &Verb,
        sink: EventSink,
        cancel: &CancelToken,
        admission: impl FnOnce() -> bool,
    ) -> cv_core::Result<Option<RunReport>> {
        self.dispatch_admission(verb, |e, v| e.run_reported(v, sink, cancel), admission)
    }

    /// Native Nostr planning is read-only over source truth but is serialized
    /// with the artifact lane so the normalized profile and HTML evidence are
    /// one coherent workspace mutation epoch. Its full stdout bypasses the
    /// bounded event stream.
    pub fn plan_nostr(
        &self,
        profile: &str,
        cancel: &CancelToken,
    ) -> cv_core::Result<NostrSignOutput> {
        let _w = write(&self.rw);
        self.ready()?;
        self.engine().plan_nostr(profile, cancel)
    }

    /// Offline Nostr signing is a serialized artifact-lane mutation. The
    /// key is borrowed only for the call and is handed to the engine's
    /// stdin-secret implementation; the scheduler never stores it.
    pub fn sign_nostr(
        &self,
        plan: &Path,
        out: &Path,
        key: &[u8],
        cancel: &CancelToken,
    ) -> cv_core::Result<NostrSignOutput> {
        let _w = write(&self.rw);
        self.ready()?;
        self.engine().sign_nostr(plan, out, key, cancel)
    }

    /// Run the fatal-watch diagnostic without ordinary stop-current-watch
    /// seat policy. The writer lock is held for the whole build, so
    /// `start_watch` cannot interleave once the empty-seat check passes.
    /// The watch mutex is only inspected and is never held across a stop
    /// or join, preserving the existing writer→watch lock order.
    pub fn run_recovery_build_caused(
        &self,
        sink: EventSink,
        cause: Option<&EventId>,
    ) -> cv_core::Result<RecoveryBuild> {
        let _w = write(&self.rw);
        self.ready()?;
        if let Some(session) = self
            .watch
            .lock()
            .unwrap()
            .as_ref()
            .map(|w| w.session().clone())
        {
            return Ok(RecoveryBuild::WatchReplaced(session));
        }
        let engine = self.engine();
        let exit = engine.run_caused(&Verb::Build, sink, cause)?;
        Ok(RecoveryBuild::Ran(exit))
    }

    fn dispatch(
        &self,
        verb: &Verb,
        run: impl FnOnce(&E, &Verb) -> cv_core::Result<ExitClass>,
    ) -> cv_core::Result<RunReport> {
        self.dispatch_admission(verb, run, || true)
            .map(|report| report.expect("unconditional admission runs"))
    }

    fn dispatch_admission(
        &self,
        verb: &Verb,
        run: impl FnOnce(&E, &Verb) -> cv_core::Result<ExitClass>,
        admission: impl FnOnce() -> bool,
    ) -> cv_core::Result<Option<RunReport>> {
        let own = own_out_dir(verb);
        let check_seat = |seat: &str| -> cv_core::Result<()> {
            if let Some(dir) = &own
                && !clear_of_seat(dir, seat)
            {
                return Err(EngineError::Refused(format!(
                    "{} must write a workspace-relative dir clear of the watch's HTML output {:?}, not {dir:?}",
                    verb.name(),
                    seat
                ))
                .into());
            }
            Ok(())
        };
        if !is_mutating(verb) {
            let _r = read(&self.rw);
            if !admission() {
                return Ok(None);
            }
            self.ready()?;
            check_seat(&self.seat())?;
            let engine = self.engine();
            let exit = run(engine.as_ref(), verb)?;
            return Ok(Some(RunReport {
                exit,
                stopped_watch: None,
                out_dir: None,
            }));
        }
        let _w = write(&self.rw);
        if !admission() {
            return Ok(None);
        }
        self.ready()?;
        check_seat(&self.seat())?;
        let mut stopped_watch = None;
        let mut out_dir = own;
        let mut verb = verb.clone();
        let seat_held = mutex(&self.watch).is_some();
        if seat_held && writes_html(&verb) {
            match &self.policy {
                SeatPolicy::StopWatch => stopped_watch = self.stop_watch(),
                SeatPolicy::SeparateOutDir(base) => {
                    if matches!(&verb, Verb::Custom { args, .. } if flag_value(args, "--profile").is_some())
                    {
                        return Err(EngineError::Refused(
                            "a profile build needs the watch stopped before taking the output partition".into()
                        ).into());
                    }
                    let n = self.isolated.fetch_add(1, Ordering::SeqCst) + 1;
                    let dir = format!("{}/{n}", base.trim_end_matches('/'));
                    if !clear_of_seat(&dir, &self.seat()) {
                        return Err(EngineError::Refused(format!(
                            "isolated build output {dir:?} must be clear of the watch's HTML output partition"
                        )).into());
                    }
                    let mut args = match &verb {
                        Verb::Custom { args, .. } => args.clone(),
                        _ => vec![],
                    };
                    args.extend(["--html-dir".to_string(), dir.clone()]);
                    verb = Verb::Custom {
                        name: "build".into(),
                        args,
                    };
                    out_dir = Some(dir);
                }
            }
        }
        let engine = self.engine();
        let exit = run(engine.as_ref(), &verb)?;
        Ok(Some(RunReport {
            exit,
            stopped_watch,
            out_dir,
        }))
    }

    /// Run one logical mutation batch under the writer lock, so a
    /// multi-write operation (migration adoption) cannot interleave with
    /// page edits, moves, deletes, builds, or watch starts instead of
    /// interleaving per file. The closure must not call back into the
    /// scheduler — the lock is not reentrant and doing so deadlocks.
    ///
    /// Scope, honestly: this serializes scheduler-mediated mutations
    /// only. An already-running watch is a separate process whose
    /// filesystem reactions do not take this lock; callers that need
    /// the batch unobserved (migration adoption) stop the watch first
    /// and restore it afterwards — see the composition root's
    /// `batch_watch_safe`.
    pub fn mutation_batch<R>(&self, f: impl FnOnce() -> R) -> R {
        let _w = write(&self.rw);
        f()
    }

    pub fn write_content(
        &self,
        draft: &PageDraft,
        base: Option<Fingerprint>,
    ) -> cv_core::Result<WriteOutcome> {
        let _w = write(&self.rw);
        self.ready()?;
        self.engine().write_content(draft, base)
    }

    /// Serialized fingerprint-checked delete.
    pub fn remove_content(&self, path: &str, base: Fingerprint) -> cv_core::Result<RemoveOutcome> {
        let _w = write(&self.rw);
        self.ready()?;
        self.engine().remove_content(path, base)
    }

    /// Serialized move: the destination write and source removal are
    /// covered by one writer lock against every other engine mutation.
    pub fn move_content(&self, mv: &PageMove) -> cv_core::Result<MoveOutcome> {
        let _w = write(&self.rw);
        self.ready()?;
        self.engine().move_content(mv)
    }

    /// Disk truth; a read, so it runs alongside other reads.
    pub fn snapshot(&self) -> cv_core::Result<ArtifactSet> {
        let _r = read(&self.rw);
        self.ready()?;
        self.engine().snapshot()
    }
}

impl<E: Engine + Sync> Drop for EngineScheduler<E> {
    fn drop(&mut self) {
        self.stop_watch();
    }
}

#[cfg(test)]
mod tests;

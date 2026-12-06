use super::*;
use cv_core::engine::{EngineCaps, EngineInfo};
use cv_core::events::engine::EngineEvent;
use cv_core::events::{Cursor, Envelope, EventId, SnapshotEpoch};
use std::sync::Condvar;
use std::sync::atomic::AtomicI64;
use std::time::Duration;

#[derive(Default)]
struct Probe {
    active_reads: AtomicI64,
    active_writes: AtomicI64,
    max_reads: AtomicI64,
    max_writes: AtomicI64,
    overlap_violation: std::sync::atomic::AtomicBool,
    verbs: Mutex<Vec<Verb>>,
    watch_stops: AtomicU64,
}

struct H(SessionId, Arc<Probe>);
impl WatchHandle for H {
    fn session(&self) -> &SessionId {
        &self.0
    }
    fn stop(&mut self) {
        self.1.watch_stops.fetch_add(1, Ordering::SeqCst);
    }
}

struct Fake(Arc<Probe>);
impl Engine for Fake {
    fn locate(&self) -> cv_core::Result<EngineInfo> {
        unreachable!()
    }
    fn capabilities(&self) -> EngineCaps {
        EngineCaps::default()
    }
    fn snapshot(&self) -> cv_core::Result<ArtifactSet> {
        unreachable!()
    }
    fn watch(&self, _: EventSink) -> cv_core::Result<Box<dyn WatchHandle>> {
        Ok(Box::new(H(SessionId("w".into()), self.0.clone())))
    }
    fn run(&self, cmd: &Verb, _: EventSink) -> cv_core::Result<ExitClass> {
        let p = &self.0;
        p.verbs.lock().unwrap().push(cmd.clone());
        let (mine, other, max) = if is_mutating(cmd) {
            (&p.active_writes, &p.active_reads, &p.max_writes)
        } else {
            (&p.active_reads, &p.active_writes, &p.max_reads)
        };
        let now = mine.fetch_add(1, Ordering::SeqCst) + 1;
        max.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(60));
        if other.load(Ordering::SeqCst) > 0 || p.active_writes.load(Ordering::SeqCst) > 1 {
            p.overlap_violation.store(true, Ordering::SeqCst);
        }
        mine.fetch_sub(1, Ordering::SeqCst);
        Ok(ExitClass::Ok)
    }
    fn run_caused(
        &self,
        cmd: &Verb,
        sink: EventSink,
        _: Option<&EventId>,
    ) -> cv_core::Result<ExitClass> {
        self.run(cmd, sink)
    }
    fn run_reported(
        &self,
        cmd: &Verb,
        mut sink: EventSink,
        _: &CancelToken,
    ) -> cv_core::Result<ExitClass> {
        let exit = self.run(cmd, Box::new(|_| {}))?;
        sink(Envelope {
            cause: None,
            workspace: cv_core::id::WorkspaceId("scheduler-test".into()),
            snapshot_epoch: SnapshotEpoch(0),
            build_id: None,
            cursor: Cursor {
                session: SessionId("reported".into()),
                seq: 0,
            },
            event_id: EventId(format!("reported-{}", cmd.name())),
            payload: cv_core::events::AppEvent::Engine(EngineEvent::VerbReported(
                cv_core::events::engine::VerbReport {
                    verb: cmd.name(),
                    argv: vec![cmd.name()],
                    exit,
                    code: Some(0),
                    duration_ms: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                    operation: None,
                },
            )),
        });
        Ok(exit)
    }
    fn write_content(
        &self,
        _: &PageDraft,
        _: Option<Fingerprint>,
    ) -> cv_core::Result<WriteOutcome> {
        unreachable!()
    }
}

fn noop() -> EventSink {
    Box::new(|_| {})
}

/// Blocker-2 probe: an adoption-style multi-file batch holds the
/// writer lock for its whole duration, so a concurrent mutating verb
/// can never interleave between two of its writes.
#[test]
fn mutation_batch_is_serialized_against_verb_writes() {
    let p = Arc::new(Probe::default());
    let s = Arc::new(EngineScheduler::new(
        Arc::new(Fake(p.clone())),
        SeatPolicy::StopWatch,
    ));

    let batch_probe = p.clone();
    let batch_sched = s.clone();
    let batch = std::thread::spawn(move || {
        batch_sched.mutation_batch(|| {
            // Three slow writes inside one batch, each indistinguishable
            // from engine writes as far as the overlap detector cares.
            for _ in 0..3 {
                let now = batch_probe.active_writes.fetch_add(1, Ordering::SeqCst) + 1;
                batch_probe.max_writes.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(50));
                if batch_probe.active_writes.load(Ordering::SeqCst) > 1 {
                    batch_probe.overlap_violation.store(true, Ordering::SeqCst);
                }
                batch_probe.active_writes.fetch_sub(1, Ordering::SeqCst);
            }
        });
    });
    std::thread::sleep(Duration::from_millis(10));
    let mut verbs = vec![];
    for _ in 0..2 {
        let s = s.clone();
        verbs.push(std::thread::spawn(move || {
            s.run(&Verb::Build, noop()).unwrap();
        }));
    }

    batch.join().unwrap();
    for v in verbs {
        v.join().unwrap();
    }
    assert!(
        !p.overlap_violation.load(Ordering::SeqCst),
        "a verb write interleaved with the in-flight mutation batch"
    );
    assert_eq!(p.max_writes.load(Ordering::SeqCst), 1);
}

struct StopGate {
    state: Mutex<(bool, bool)>,
    wake: Condvar,
}

fn released_race_probe() -> Arc<RaceProbe> {
    let probe = Arc::new(RaceProbe::default());
    probe.gate.state.lock().unwrap().1 = true;
    probe
}

struct RaceProbe {
    live: std::sync::atomic::AtomicBool,
    attempts: AtomicU64,
    gate: StopGate,
    stopped: std::sync::atomic::AtomicBool,
}

impl Default for RaceProbe {
    fn default() -> Self {
        Self {
            live: std::sync::atomic::AtomicBool::new(false),
            attempts: AtomicU64::new(0),
            gate: StopGate {
                state: Mutex::new((false, false)),
                wake: Condvar::new(),
            },
            stopped: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

struct RaceWatch {
    session: SessionId,
    probe: Arc<RaceProbe>,
}

impl WatchHandle for RaceWatch {
    fn session(&self) -> &SessionId {
        &self.session
    }
    fn stop(&mut self) {
        {
            let mut state = self.probe.gate.state.lock().unwrap();
            state.0 = true;
            self.probe.gate.wake.notify_all();
            while !state.1 {
                state = self.probe.gate.wake.wait(state).unwrap();
            }
        }
        self.probe.live.store(false, Ordering::SeqCst);
        self.probe.stopped.store(true, Ordering::SeqCst);
    }
}

struct RaceEngine(Arc<RaceProbe>);
impl Engine for RaceEngine {
    fn locate(&self) -> cv_core::Result<EngineInfo> {
        unreachable!()
    }
    fn capabilities(&self) -> EngineCaps {
        EngineCaps::default()
    }
    fn snapshot(&self) -> cv_core::Result<ArtifactSet> {
        unreachable!()
    }
    fn watch(&self, _: EventSink) -> cv_core::Result<Box<dyn WatchHandle>> {
        self.probe().attempts.fetch_add(1, Ordering::SeqCst);
        if self.probe().live.swap(true, Ordering::SeqCst) {
            return Err(EngineError::WatchAlreadyLive.into());
        }
        Ok(Box::new(RaceWatch {
            session: SessionId("race".into()),
            probe: self.probe().clone(),
        }))
    }
    fn run(&self, _: &Verb, _: EventSink) -> cv_core::Result<ExitClass> {
        Ok(ExitClass::Ok)
    }
    fn run_caused(
        &self,
        cmd: &Verb,
        sink: EventSink,
        _: Option<&EventId>,
    ) -> cv_core::Result<ExitClass> {
        self.run(cmd, sink)
    }
    fn write_content(
        &self,
        _: &PageDraft,
        _: Option<Fingerprint>,
    ) -> cv_core::Result<WriteOutcome> {
        unreachable!()
    }
}

impl RaceEngine {
    fn probe(&self) -> &Arc<RaceProbe> {
        &self.0
    }
}

/// Publication refusal must be atomic too: the child is stopped before
/// the start lock opens, so a replacement can never observe the
/// unpublished transient as already-live.
#[test]
fn an_unpublished_watch_is_stopped_before_the_next_start() {
    let probe = released_race_probe();
    let sched = EngineScheduler::new(Arc::new(RaceEngine(probe.clone())), SeatPolicy::StopWatch);
    let first = sched
        .start_watch_with_publication(noop(), |_| (false, ()))
        .result
        .unwrap();
    assert_eq!(first, None);
    assert!(probe.stopped.load(Ordering::SeqCst));
    assert!(!probe.live.load(Ordering::SeqCst));
    assert!(sched.watch_session().is_none());

    let published = sched
        .start_watch_with_publication(noop(), |_| (true, ()))
        .result
        .unwrap();
    assert_eq!(published, Some(SessionId("race".into())));
    assert_eq!(sched.watch_session(), Some(SessionId("race".into())));
}

/// Concurrent restores serialize through the one watch seat: exactly
/// one start publishes and the loser sees already-live, never a second
/// engine watch or a zero-watch terminal state.
#[test]
fn double_restore_never_duplicates_a_watch_session() {
    for rep in 0..20 {
        let probe = released_race_probe();
        let sched = Arc::new(EngineScheduler::new(
            Arc::new(RaceEngine(probe.clone())),
            SeatPolicy::StopWatch,
        ));
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let mut starts = Vec::new();
        for _ in 0..2 {
            let sched = sched.clone();
            let barrier = barrier.clone();
            starts.push(std::thread::spawn(move || {
                barrier.wait();
                sched.start_watch(noop())
            }));
        }
        let results: Vec<_> = starts.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "rep {rep}: {results:?}"
        );
        assert_eq!(
            results
                .iter()
                .filter(|r| r
                    .as_ref()
                    .is_err_and(|e| e.to_string().contains("already live")))
                .count(),
            1,
            "rep {rep}: {results:?}"
        );
        assert!(sched.watch_session().is_some());
        let live = sched.watch_session().unwrap();
        assert!(sched.stop_watch_session(&live));
    }
}

/// Round-5 concurrent stop/start shape: while a process stop is still
/// joined inside the scheduler slot, a restore must not observe an
/// empty slot and lose to the engine's still-live watch bit. The start
/// waits for the stop to converge, then installs exactly one session.
#[test]
fn concurrent_stop_and_start_cannot_observe_a_half_stopped_watch() {
    for rep in 0..20 {
        let probe = Arc::new(RaceProbe::default());
        let sched = Arc::new(EngineScheduler::new(
            Arc::new(RaceEngine(probe.clone())),
            SeatPolicy::StopWatch,
        ));
        let first = sched.start_watch(noop()).unwrap();
        let stopper = {
            let sched = sched.clone();
            std::thread::spawn(move || sched.stop_watch_session(&first))
        };
        {
            let mut state = probe.gate.state.lock().unwrap();
            while !state.0 {
                state = probe.gate.wake.wait(state).unwrap();
            }
        }
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let starter = {
            let sched = sched.clone();
            std::thread::spawn(move || {
                started_tx.send(()).unwrap();
                sched.start_watch(noop())
            })
        };
        started_rx.recv().unwrap();
        probe.gate.state.lock().unwrap().1 = true;
        probe.gate.wake.notify_all();
        assert!(stopper.join().unwrap(), "the original session stopped");
        let started = starter.join().unwrap();
        assert!(
            started.is_ok(),
            "rep {rep}: restore lost to a half-stopped watch: {started:?}"
        );
        assert!(probe.stopped.load(Ordering::SeqCst));
        assert!(sched.watch_session().is_some());
        let live = sched.watch_session().unwrap();
        assert!(sched.stop_watch_session(&live));
    }
}

/// A failed refresh is closed evidence owned by the scheduler: even
/// though the old engine object remains installed for identity, no
/// engine route may use it until a later serialized replacement passes.
#[test]
fn failed_engine_replacement_closes_routes_until_a_serialized_retry_succeeds() {
    let sched = EngineScheduler::new(
        Arc::new(Fake(Arc::new(Probe::default()))),
        SeatPolicy::StopWatch,
    );
    assert!(sched.readiness().is_ok());

    let err = sched
        .replace_engine_with(|| -> Result<(Arc<Fake>, String), &'static str> {
            Err("replacement probe failed")
        })
        .err()
        .expect("the replacement probe fails");
    assert_eq!(err, "replacement probe failed");
    assert!(sched.readiness().is_err());
    assert!(
        sched.run(&Verb::Build, noop()).is_err(),
        "a route must not keep using the retained engine after a failed refresh"
    );

    let retry = sched
        .replace_engine_with(|| -> Result<(Arc<Fake>, String), &'static str> {
            Ok((Arc::new(Fake(Arc::new(Probe::default()))), "dist".into()))
        })
        .expect("serialized retry installs a healthy incarnation");
    assert!(Arc::ptr_eq(&retry, &sched.engine()));
    assert!(sched.readiness().is_ok());
}

/// Config refresh must reuse the scheduler's serialization identity,
/// not race it: replacement cannot enter a held mutation batch, and it
/// retires the old-config watch before the new incarnation is visible.
#[test]
fn engine_replacement_is_serialized_and_stops_the_old_watch() {
    let old_probe = Arc::new(Probe::default());
    let old = Arc::new(Fake(old_probe.clone()));
    let new_probe = Arc::new(Probe::default());
    let new = Arc::new(Fake(new_probe));
    let s = Arc::new(EngineScheduler::new(old, SeatPolicy::StopWatch));
    s.start_watch(noop()).unwrap();
    assert_eq!(old_probe.watch_stops.load(Ordering::SeqCst), 0);

    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let batch_sched = s.clone();
    let batch = std::thread::spawn(move || {
        batch_sched.mutation_batch(|| {
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
    });
    entered_rx.recv().unwrap();

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let replace_sched = s.clone();
    let replacement = new.clone();
    let replace = std::thread::spawn(move || {
        replace_sched
            .replace_engine_with(|| {
                Ok::<_, std::convert::Infallible>((replacement, "dist".to_string()))
            })
            .unwrap();
        done_tx.send(()).unwrap();
    });
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        done_rx.try_recv().is_err(),
        "replacement entered the in-flight mutation batch"
    );
    release_tx.send(()).unwrap();
    batch.join().unwrap();
    done_rx.recv().unwrap();
    replace.join().unwrap();

    assert_eq!(
        old_probe.watch_stops.load(Ordering::SeqCst),
        1,
        "the old incarnation's watch was retired before the swap"
    );
    assert!(s.watch_session().is_none());
    assert!(Arc::ptr_eq(&s.engine(), &new));
}

#[test]
fn reads_parallel_writes_serial() {
    let p = Arc::new(Probe::default());
    let s = Arc::new(EngineScheduler::new(
        Arc::new(Fake(p.clone())),
        SeatPolicy::StopWatch,
    ));
    let verbs = [
        Verb::Validate,
        Verb::Check,
        Verb::Graph,
        Verb::Build,
        Verb::Build,
        Verb::Validate,
        Verb::Build,
    ];
    std::thread::scope(|sc| {
        for v in &verbs {
            let s = s.clone();
            sc.spawn(move || s.run(v, noop()).unwrap());
        }
    });
    assert_eq!(p.max_writes.load(Ordering::SeqCst), 1);
    assert!(!p.overlap_violation.load(Ordering::SeqCst));
    // Not a timing assertion on a loaded CI box: the 3 leading reads
    // were released together, so >1 normally overlaps; never require it.
    assert!(p.max_reads.load(Ordering::SeqCst) >= 1);
}

#[test]
fn one_watch_and_seat_policies() {
    let p = Arc::new(Probe::default());
    let s = EngineScheduler::new(Arc::new(Fake(p.clone())), SeatPolicy::StopWatch);
    s.start_watch(noop()).unwrap();
    assert!(s.start_watch(noop()).is_err(), "second watch refused");
    // Exports don't touch dist/: watch keeps the seat.
    let r = s
        .run(
            &Verb::Export {
                kind: cv_core::engine::ExportKind::Rag,
            },
            noop(),
        )
        .unwrap();
    assert_eq!(r.stopped_watch, None);
    let r = s.run(&Verb::Build, noop()).unwrap();
    assert_eq!(r.stopped_watch, Some(SessionId("w".into())));
    assert_eq!(p.watch_stops.load(Ordering::SeqCst), 1);
    assert!(s.watch_session().is_none());

    let p = Arc::new(Probe::default());
    let s = EngineScheduler::new(
        Arc::new(Fake(p.clone())),
        SeatPolicy::SeparateOutDir(".cv/out".into()),
    );
    s.start_watch(noop()).unwrap();
    let r = s.run(&Verb::Build, noop()).unwrap();
    assert_eq!(r.out_dir.as_deref(), Some(".cv/out/1"));
    assert_eq!(p.watch_stops.load(Ordering::SeqCst), 0);
    assert_eq!(
        p.verbs.lock().unwrap().last().unwrap(),
        &Verb::Custom {
            name: "build".into(),
            args: vec!["--html-dir".into(), ".cv/out/1".into()]
        }
    );
}

#[test]
fn a_reported_build_takes_the_seat_like_any_build() {
    let p = Arc::new(Probe::default());
    let s = EngineScheduler::new(Arc::new(Fake(p.clone())), SeatPolicy::StopWatch);
    s.start_watch(noop()).unwrap();
    let cancel = CancelToken::new();
    let r = s
        .run_reported(&Verb::Impact { id: "index".into() }, noop(), &cancel)
        .unwrap();
    assert_eq!(r.stopped_watch, None, "a read leaves the watch alone");
    let r = s.run_reported(&Verb::Build, noop(), &cancel).unwrap();
    assert_eq!(r.stopped_watch, Some(SessionId("w".into())));
    assert_eq!(p.watch_stops.load(Ordering::SeqCst), 1);
}

#[test]
fn a_stale_handle_cannot_stop_the_watch_that_replaced_it() {
    let p = Arc::new(Probe::default());
    let s = EngineScheduler::new(Arc::new(Fake(p.clone())), SeatPolicy::StopWatch);
    s.start_watch(noop()).unwrap();
    assert!(!s.stop_watch_session(&SessionId("earlier".into())));
    assert_eq!(s.watch_session(), Some(SessionId("w".into())));
    assert!(s.stop_watch_session(&SessionId("w".into())));
    assert!(s.watch_session().is_none());
    assert_eq!(p.watch_stops.load(Ordering::SeqCst), 1);
}

#[test]
fn recovery_build_abandons_when_a_watch_replaces_the_fatal_session() {
    let p = Arc::new(Probe::default());
    let s = EngineScheduler::new(Arc::new(Fake(p.clone())), SeatPolicy::StopWatch);
    let fatal = s.start_watch(noop()).unwrap();
    assert!(s.stop_watch_session(&fatal));
    // A palette/manual build takes the empty writer seat first. The
    // replacement it installs is the exact interleaving delayed
    // recovery must not stop when it reaches its own writer seat.
    s.run(&Verb::Build, noop()).unwrap();
    let replacement = s.start_watch(noop()).unwrap();

    let outcome = s.run_recovery_build_caused(noop(), None).unwrap();
    assert_eq!(outcome, RecoveryBuild::WatchReplaced(replacement.clone()));
    assert_eq!(s.watch_session(), Some(replacement));
    assert_eq!(
        p.watch_stops.load(Ordering::SeqCst),
        1,
        "only the fatal session was stopped"
    );
    assert_eq!(
        p.verbs.lock().unwrap().as_slice(),
        [Verb::Build],
        "only the manual build ran; the abandoned diagnostic did not"
    );
}

#[test]
fn recovery_build_runs_after_the_fatal_session_when_no_watch_intervenes() {
    let p = Arc::new(Probe::default());
    let s = EngineScheduler::new(Arc::new(Fake(p.clone())), SeatPolicy::StopWatch);
    let fatal = s.start_watch(noop()).unwrap();
    assert!(s.stop_watch_session(&fatal));

    let outcome = s.run_recovery_build_caused(noop(), None).unwrap();
    assert_eq!(outcome, RecoveryBuild::Ran(ExitClass::Ok));
    assert_eq!(p.verbs.lock().unwrap().as_slice(), [Verb::Build]);
    assert!(s.watch_session().is_none());
}

fn ir(out: &str) -> Verb {
    Verb::Ir {
        out: out.into(),
        input: None,
    }
}

#[test]
fn an_ir_projection_runs_beside_the_watch_under_either_policy() {
    for policy in [
        SeatPolicy::StopWatch,
        SeatPolicy::SeparateOutDir(".cv/out".into()),
    ] {
        let p = Arc::new(Probe::default());
        let s = EngineScheduler::new(Arc::new(Fake(p.clone())), policy.clone());
        s.start_watch(noop()).unwrap();
        let r = s.run(&ir(crate::verbs::IR_DIR), noop()).unwrap();
        assert_eq!(r.stopped_watch, None, "{policy:?}");
        assert_eq!(r.out_dir.as_deref(), Some(".cv/ir"), "{policy:?}");
        assert_eq!(p.watch_stops.load(Ordering::SeqCst), 0, "{policy:?}");
        assert_eq!(s.watch_session(), Some(SessionId("w".into())));
        // Passed through as is, not redirected to an isolated --html-dir.
        assert_eq!(p.verbs.lock().unwrap().as_slice(), [ir(".cv/ir")]);
    }
}

#[test]
fn an_own_output_verb_is_refused_the_watch_seat() {
    let p = Arc::new(Probe::default());
    let s = EngineScheduler::new(Arc::new(Fake(p.clone())), SeatPolicy::StopWatch);
    s.start_watch(noop()).unwrap();
    let custom = |out: &str| Verb::Custom {
        name: "build".into(),
        args: vec!["--out".into(), out.into()],
    };
    for verb in [
        ir("dist"),
        ir("./dist/"),
        ir("Dist"),
        ir("dist/ir"),
        ir("dist.boris-stage"),
        ir("dist.boris-sitemap-prev/ir"),
        ir("."),
        ir(""),
        ir("../elsewhere"),
        ir("/abs/ir"),
        custom("dist"),
    ] {
        let err = s.run(&verb, noop()).unwrap_err();
        assert!(err.to_string().contains("clear of"), "{verb:?}: {err}");
    }
    assert!(p.verbs.lock().unwrap().is_empty(), "nothing reached Boris");
    assert_eq!(p.watch_stops.load(Ordering::SeqCst), 0);

    // The seat is the configured HTML dir, not a hard-coded name.
    let p = Arc::new(Probe::default());
    let s =
        EngineScheduler::new(Arc::new(Fake(p.clone())), SeatPolicy::StopWatch).with_seat("site");
    assert!(s.run(&ir("site/ir"), noop()).is_err());
    assert!(s.run(&ir("dist"), noop()).is_ok());
}

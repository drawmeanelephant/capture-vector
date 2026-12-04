//! Live smoke against a REAL pinned boris (2026.12.0 / ebe3ddc). Ignored by
//! default; run with
//! `CV_BORIS_BIN=/path/to/boris cargo test -p cv-engine --test live_smoke -- --ignored`.

use cv_core::engine::{Engine, ExitClass, Verb};
use cv_core::events::AppEvent;
use cv_core::events::engine::EngineEvent;
use cv_engine::{EngineConfig, ProcessEngine};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

fn workspace(corpus: &str, sub: &str) -> tempfile::TempDir {
    let t = tempfile::Builder::new()
        .prefix("cv-live-")
        .tempdir()
        .unwrap();
    copy_tree(
        &cv_fixtures::fixtures_root().join("corpus-src").join(corpus),
        &t.path().join(sub),
    );
    t
}

#[test]
#[ignore = "needs a real pinned boris via CV_BORIS_BIN"]
fn live_pinned_boris() {
    let ws = workspace("happy", "");
    let engine = ProcessEngine::start(EngineConfig::new(ws.path())).expect("gate");
    eprintln!(
        "identity: {:?}\nprobe: {:?}",
        engine.identity(),
        engine.report()
    );
    assert_eq!(engine.identity().version, "boris/2026.12.0");

    assert_eq!(
        engine.run(&Verb::Build, Box::new(|_| {})).unwrap(),
        ExitClass::Ok
    );
    assert!(engine.snapshot().unwrap().html.is_some());
    assert_eq!(
        engine.run(&Verb::Validate, Box::new(|_| {})).unwrap(),
        ExitClass::Ok
    );

    let broken = workspace("broken-frontmatter", "content");
    let b = ProcessEngine::start(EngineConfig::new(broken.path())).unwrap();
    assert_eq!(
        b.run(&Verb::Validate, Box::new(|_| {})).unwrap(),
        ExitClass::ContentFailure
    );

    if engine.capabilities().watch {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let mut h = engine
            .watch(Box::new(move |e| g.lock().unwrap().push(e)))
            .unwrap();
        let t = Instant::now();
        while !got.lock().unwrap().iter().any(|e| {
            matches!(
                &e.payload,
                AppEvent::Engine(EngineEvent::BuildFinished { .. })
            )
        }) {
            assert!(
                t.elapsed() < Duration::from_secs(60),
                "{:?}",
                got.lock().unwrap()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        h.stop();
    }
}

#[test]
#[ignore = "needs a real pinned boris via CV_BORIS_BIN"]
fn every_pinned_starter_builds_validates_and_watches_its_profile() {
    use cv_core::engine::CancelToken;
    use cv_engine::init::Initializer;
    use cv_engine::probe::WatchMode;
    use cv_engine::{EngineScheduler, SeatPolicy};

    let parent = tempfile::tempdir().unwrap();
    let cfg = EngineConfig::new(parent.path());
    let init = Initializer::locate(&cfg.locator, parent.path(), cfg.pin).unwrap();
    let cancel = CancelToken::new();
    let starters = init.starters(parent.path(), &cancel).unwrap();
    assert_eq!(starters.archetypes.len(), 6);

    for archetype in starters.archetypes {
        let root = parent.path().join(&archetype);
        let created = init.create(&root, &archetype, &cancel).unwrap();
        assert_eq!(
            created.output.outcome.class(),
            Some(ExitClass::Ok),
            "{archetype}"
        );

        let cfg = EngineConfig::new(&root);
        let engine = Arc::new(ProcessEngine::start(cfg.clone()).unwrap());
        let scheduler = EngineScheduler::new(engine.clone(), SeatPolicy::StopWatch);
        for verb in [Verb::Validate, Verb::Build] {
            let out = engine.run_verb(&verb, &cancel).unwrap();
            assert_eq!(
                out.outcome.class(),
                Some(ExitClass::Ok),
                "{archetype} {verb:?}: {}",
                out.stderr
            );
        }
        assert!(
            root.join("dist/_boris/proof/artifacts.json").is_file(),
            "{archetype}"
        );
        watch_initial(&scheduler, &root, &archetype);

        if ["cookbook", "textile"].contains(&archetype.as_str()) {
            let exit = scheduler
                .run(&engine.ir_projection(), Box::new(|_| {}))
                .unwrap()
                .exit;
            assert_eq!(exit, ExitClass::Ok, "{archetype} projection");
            let graph = std::fs::read(root.join(".cv/ir/graph.json")).unwrap();
            let graph: serde_json::Value = serde_json::from_slice(&graph).unwrap();
            let suffix = if archetype == "cookbook" {
                ".cook"
            } else {
                ".textile"
            };
            assert!(
                graph["nodes"].as_array().unwrap().iter().any(|node| {
                    node["sourcePath"]
                        .as_str()
                        .is_some_and(|path| path.ends_with(suffix))
                }),
                "{archetype} source is missing from the IR projection"
            );
        }

        let mut report = engine.report().clone();
        report.watch_mode = WatchMode::OneShotFallback;
        let fallback = Arc::new(ProcessEngine::with_report(
            cfg,
            engine.identity().clone(),
            report,
        ));
        watch_initial(
            &EngineScheduler::new(fallback, SeatPolicy::StopWatch),
            &root,
            &archetype,
        );
        eprintln!("{archetype}: validate, build and both watch routes passed");
    }
}

fn watch_initial(
    scheduler: &cv_engine::EngineScheduler<ProcessEngine>,
    root: &Path,
    archetype: &str,
) {
    if root.join("dist").is_dir() {
        std::fs::remove_dir_all(root.join("dist")).unwrap();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    scheduler
        .start_watch(Box::new(move |event| {
            let _ = tx.send(event.payload);
        }))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let result = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        match result {
            Ok(AppEvent::Engine(EngineEvent::BuildFinished { .. })) => break,
            Ok(AppEvent::Engine(
                event @ (EngineEvent::BuildFailed { .. } | EngineEvent::WatchSessionEnded { .. }),
            )) => {
                panic!("{archetype} watch: {event:?}");
            }
            Ok(_) => {}
            Err(error) => panic!("{archetype} watch: {error}"),
        }
    }
    scheduler.stop_watch();
    assert!(
        root.join("dist/_boris/proof/artifacts.json").is_file(),
        "{archetype}"
    );
}

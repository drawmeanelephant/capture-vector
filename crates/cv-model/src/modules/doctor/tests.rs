use super::*;
use crate::modules::migrate::LabState;
use crate::modules::research::OliverState;
use crate::workbench::{ShellRequest, Workbench};
use cv_core::diagnostic::Span;
use cv_core::engine::EngineCaps;
use cv_core::events::{EventId, SessionId, SnapshotEpoch};
use cv_core::id::WorkspaceId;

fn env(session: &str, seq: u64, payload: AppEvent) -> Envelope {
    Envelope {
        cause: None,
        workspace: WorkspaceId("w".into()),
        snapshot_epoch: SnapshotEpoch(1),
        build_id: None,
        cursor: Cursor {
            session: SessionId(session.into()),
            seq,
        },
        event_id: EventId(format!("{session}-{seq}")),
        payload,
    }
}

fn engine(session: &str, seq: u64, ev: EngineEvent) -> Envelope {
    env(session, seq, AppEvent::Engine(ev))
}

fn caused(mut env: Envelope, cause: &Envelope) -> Envelope {
    env.cause = Some(cause.event_id.clone());
    env
}

fn hello() -> EngineEvent {
    EngineEvent::WatchSessionStarted {
        schema: 1,
        compiler: "boris/2026.12.0".into(),
    }
}

fn diag(code: &str) -> Diagnostic {
    Diagnostic {
        code: code.into(),
        severity: Severity::Error,
        span: Some(Span {
            path: "index.md".into(),
            start: 0,
            end: 1,
            line: 2,
            col: 3,
        }),
        message: "unknown key".into(),
        build_version: None,
    }
}

fn located(path: &str) -> EngineState {
    EngineState::Located(Located {
        source: EngineSource::Path,
        path: path.into(),
        version: "boris/2026.12.0".into(),
        vcs_revision: "ebe3ddc".into(),
        build_info_raw: r#"{"format":"boris-build-info","version":"boris/2026.12.0","vcsRevision":"ebe3ddc","signingToken":"leak"}"#.into(),
    })
}

fn test_oliver_pin() -> Pin {
    Pin {
        version: "oliver 1.3.0".into(),
        vcs_revision: "967bfdf428ff58b9b6e292d2f0d05184e929fb92".into(),
    }
}

fn module(f: Facts) -> DoctorModule {
    let feed = Feed::default();
    feed.update(|x| *x = f);
    DoctorModule::new(feed)
}

fn rows(m: &DoctorModule, nav: &str) -> Vec<RowModel> {
    (0..m.list_len(Some(nav)))
        .map(|i| m.row(Some(nav), i))
        .collect()
}

fn fatal_initial(session: &str, seq: u64) -> Envelope {
    engine(
        session,
        seq,
        EngineEvent::BuildFailed {
            phase: BuildPhase::Initial,
            diagnostics: vec![],
            recoverable: false,
        },
    )
}

fn diagnostic_failure(session: &str, seq: u64, code: &str) -> Envelope {
    engine(
        session,
        seq,
        EngineEvent::BuildFailed {
            phase: BuildPhase::Initial,
            diagnostics: vec![diag(code)],
            recoverable: true,
        },
    )
}

fn verb_finished(session: &str, seq: u64, verb: &str) -> Envelope {
    engine(
        session,
        seq,
        EngineEvent::VerbFinished {
            verb: verb.into(),
            exit: ExitClass::ContentFailure,
        },
    )
}

fn build_finished(session: &str, seq: u64) -> Envelope {
    engine(
        session,
        seq,
        EngineEvent::BuildFinished {
            phase: BuildPhase::Initial,
            pages_written: 0,
            diagnostics: vec![],
            duration_ms: 1,
        },
    )
}

fn ended(session: &str, seq: u64, exit: Option<cv_core::events::engine::WatchExit>) -> Envelope {
    engine(
        session,
        seq,
        EngineEvent::WatchSessionEnded {
            reason: WatchEndReason::Desync,
            exit,
        },
    )
}

#[test]
fn a_fatal_failure_takes_diagnostics_only_from_its_recovery_window() {
    let mut w = WatchLog::default();
    w.ingest(&engine("s", 0, hello()));
    let fatal = fatal_initial("s", 1);
    w.ingest(&fatal);
    // An ordinary later build in the same live session is not the diagnostic
    // one-shot: the watch must have ended before recovery can be running.
    w.ingest(&diagnostic_failure("s", 2, "EEARLY"));
    assert!(!w.fatal.as_ref().unwrap().from_followup);
    assert!(w.fatal.as_ref().unwrap().diagnostics.is_empty());

    w.ingest(&ended("s", 3, None));
    w.ingest(&caused(diagnostic_failure("s", 4, "EFRONTMATTER"), &fatal));
    assert!(!w.fatal.as_ref().unwrap().from_followup);
    w.ingest(&caused(verb_finished("s", 5, "build"), &fatal));
    let f = w.fatal.as_ref().unwrap();
    assert!(f.from_followup);
    assert_eq!(f.diagnostics[0].code, "EFRONTMATTER");
    assert_eq!(w.last_cursor.as_ref().unwrap().session.0, "s");
    assert_eq!(w.engine_events, 6);
}

#[test]
fn an_uncaused_one_shot_build_in_the_recovery_window_is_ineligible() {
    let mut w = WatchLog::default();
    w.ingest(&engine("s", 0, hello()));
    let fatal = fatal_initial("s", 1);
    w.ingest(&fatal);
    w.ingest(&ended("s", 2, None));
    // A publish preflight or any other one-shot `build` shares this cursor
    // session. Without the fatal event as its explicit cause, it must neither
    // supply diagnostics nor close the recovery window.
    w.ingest(&diagnostic_failure("s", 3, "EPUBLISH"));
    w.ingest(&verb_finished("s", 4, "build"));
    assert!(!w.fatal.as_ref().unwrap().from_followup);
    assert!(w.fatal.as_ref().unwrap().diagnostics.is_empty());

    w.ingest(&caused(diagnostic_failure("s", 5, "EFRONTMATTER"), &fatal));
    w.ingest(&caused(verb_finished("s", 6, "build"), &fatal));
    let f = w.fatal.as_ref().unwrap();
    assert!(f.from_followup);
    assert_eq!(f.diagnostics[0].code, "EFRONTMATTER");
}

#[test]
fn an_ir_projection_in_the_recovery_window_is_not_the_diagnostic_build() {
    let mut w = WatchLog::default();
    w.ingest(&engine("s", 0, hello()));
    let fatal = fatal_initial("s", 1);
    w.ingest(&fatal);
    w.ingest(&ended("s", 2, None));
    w.ingest(&diagnostic_failure("s", 3, "EIR"));
    w.ingest(&verb_finished("s", 4, "ir"));
    assert!(!w.fatal.as_ref().unwrap().from_followup);
    assert!(w.fatal.as_ref().unwrap().diagnostics.is_empty());

    w.ingest(&caused(diagnostic_failure("s", 5, "EFRONTMATTER"), &fatal));
    w.ingest(&caused(verb_finished("s", 6, "build"), &fatal));
    let f = w.fatal.as_ref().unwrap();
    assert!(f.from_followup);
    assert_eq!(f.diagnostics[0].code, "EFRONTMATTER");
}

#[test]
fn a_finished_recovery_build_closes_the_window_before_later_ir_output() {
    let mut w = WatchLog::default();
    w.ingest(&engine("s", 0, hello()));
    let fatal = fatal_initial("s", 1);
    w.ingest(&fatal);
    w.ingest(&ended("s", 2, None));
    w.ingest(&caused(build_finished("s", 3), &fatal));
    w.ingest(&caused(verb_finished("s", 4, "build"), &fatal));
    w.ingest(&diagnostic_failure("s", 5, "EIR"));
    w.ingest(&verb_finished("s", 6, "ir"));
    let f = w.fatal.as_ref().unwrap();
    assert!(!f.from_followup);
    assert!(f.diagnostics.is_empty());
}

#[test]
fn a_new_watch_session_closes_the_fatal_recovery_window() {
    let mut w = WatchLog::default();
    w.ingest(&engine("s", 0, hello()));
    w.ingest(&fatal_initial("s", 1));
    w.ingest(&ended("s", 2, None));
    w.ingest(&engine("r", 0, hello()));
    w.ingest(&diagnostic_failure("r", 1, "ENEW"));
    let f = w.fatal.as_ref().unwrap();
    assert!(!f.from_followup);
    assert!(f.diagnostics.is_empty(), "unrelated diagnostics grafted");
    assert_eq!(w.session.as_deref(), Some("r"));
}

#[test]
fn watch_process_exit_and_last_verb_exit_are_separate_facts() {
    use cv_core::events::engine::WatchExit;
    let mut m = module(Facts::default());
    m.ingest(&engine("s", 0, hello()));
    m.ingest(&engine(
        "s",
        1,
        EngineEvent::VerbFinished {
            verb: "ir".into(),
            exit: ExitClass::Ok,
        },
    ));
    m.ingest(&ended("s", 2, Some(WatchExit::Exited { code: 1 })));
    let r = rows(&m, "watch");
    let process = r.iter().find(|r| r.key == "watch.process-exit").unwrap();
    assert_eq!(process.title, "Watch process exit");
    assert_eq!(process.detail, "1 (content)");
    let verb = r.iter().find(|r| r.key == "watch.verb-exit").unwrap();
    assert_eq!(verb.title, "Last verb exit");
    assert_eq!(verb.detail, "0 (ok)");
    assert!(r.iter().all(|r| r.title != "Last exit"));
}

#[test]
fn a_watch_is_dead_after_disclosure_until_the_next_handshake() {
    let mut w = WatchLog::default();
    w.ingest(&engine("s1", 0, hello()));
    assert!(w.live());
    w.ingest(&env(
        "shell",
        1,
        AppEvent::Shell(ShellEvent::Degraded {
            reason: DegradedReason::WatchDead,
        }),
    ));
    assert!(!w.live() && w.dead);
    w.ingest(&engine("s2", 0, hello()));
    assert!(w.live());
    assert_eq!(w.session.as_deref(), Some("s2"));
}

#[test]
fn an_absent_engine_lists_every_searched_path_and_counts_as_a_problem() {
    let m = module(Facts {
        engine: EngineState::NotFound,
        candidates: vec![
            (EngineSource::Bundled, "/app/engines/boris".into()),
            (EngineSource::Path, "/usr/bin/boris".into()),
        ],
        ..Facts::default()
    });
    let r = rows(&m, "engine");
    assert_eq!(r[0].title, "Boris not found");
    assert_eq!(r[0].detail, "2 searched");
    assert_eq!(r[0].rail, Some(Tone::Error));
    let nav = m.nav();
    assert_eq!(nav.items[0].count, Some(1));
    let search = m.reading("engine.search");
    let paths: Vec<_> = search.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(paths.contains(&"/app/engines/boris") && paths.contains(&"/usr/bin/boris"));
}

#[test]
fn a_located_engine_shows_its_path_source_and_build_info() {
    let m = module(Facts {
        engine: located("/opt/boris/bin/boris"),
        pin: Pin {
            version: "boris/2026.12.0".into(),
            vcs_revision: "ebe3ddc".into(),
        },
        candidates: vec![(EngineSource::Path, "/opt/boris/bin/boris".into())],
        ..Facts::default()
    });
    let keys: Vec<_> = rows(&m, "engine").into_iter().map(|r| r.key).collect();
    assert_eq!(
        keys,
        [
            "engine.status",
            "engine.path",
            "engine.source",
            "engine.version",
            "engine.build-info",
            "engine.pin",
            "engine.search"
        ]
    );
    assert_eq!(m.row(Some("engine"), 1).title, "/opt/boris/bin/boris");
    assert_eq!(m.row(Some("engine"), 2).detail, "PATH");
    let pin = m.row(Some("engine"), 5);
    assert_eq!(pin.badge, Some(Chip::new("match", Tone::Ok)));
    assert!(m.nav().items.iter().all(|n| n.count.is_none()));
    let search = m.reading("engine.search");
    assert_eq!(search.lines.last().unwrap().label.as_deref(), Some("used"));
}

#[test]
fn a_version_mismatch_names_what_was_found_and_the_pin() {
    let m = module(Facts {
        engine: EngineState::VersionMismatch {
            source: EngineSource::Path,
            path: "/usr/local/bin/boris".into(),
            found: "boris/0.8.2".into(),
            found_vcs: Some("ce40d78".into()),
        },
        pin: Pin {
            version: "boris/2026.12.0".into(),
            vcs_revision: "ebe3ddc".into(),
        },
        ..Facts::default()
    });
    let r = rows(&m, "engine");
    assert_eq!(r[0].title, "boris/0.8.2");
    assert_eq!(r[0].detail, "PATH");
    let status = m.reading("engine.status");
    assert!(
        status
            .lines
            .iter()
            .any(|l| l.text == "boris/2026.12.0 @ ebe3ddc")
    );
    let pin = r.iter().find(|r| r.key == "engine.pin").unwrap();
    assert_eq!(pin.badge, Some(Chip::new("differs", Tone::Warn)));
}

fn lab_pin() -> Pin {
    Pin {
        version: "boris-migration-lab/0.8.1".into(),
        vcs_revision: "ab941b61e77fcf68ea53bd938e7de1a48bef2f28".into(),
    }
}

#[test]
fn a_located_lab_shows_its_path_source_version_and_matching_pin() {
    let m = module(Facts {
        lab: Lab {
            state: LabState::Located {
                tool_id: "boris-migration-lab/0.8.1".into(),
                source: "bundled".into(),
                path: "/app/engines/boris-migration-lab".into(),
            },
            pin: lab_pin(),
            candidates: vec![(
                EngineSource::Bundled,
                "/app/engines/boris-migration-lab".into(),
            )],
        },
        ..Facts::default()
    });
    let keys: Vec<_> = rows(&m, "lab").into_iter().map(|r| r.key).collect();
    assert_eq!(
        keys,
        [
            "lab.status",
            "lab.path",
            "lab.source",
            "lab.version",
            "lab.pin",
            "lab.search"
        ]
    );
    let r = rows(&m, "lab");
    assert_eq!(r[0].title, "boris-migration-lab/0.8.1");
    assert_eq!(r[0].detail, "bundled");
    assert_eq!(r[0].badge, Some(Chip::new("OK", Tone::Ok)));
    assert_eq!(r[1].title, "/app/engines/boris-migration-lab");
    assert_eq!(r[4].badge, Some(Chip::new("match", Tone::Ok)));
    let search = m.reading("lab.search");
    assert_eq!(search.lines.last().unwrap().label.as_deref(), Some("used"));
    assert!(m.nav().items.iter().all(|n| n.count.is_none()));
}

#[test]
fn an_absent_lab_lists_every_searched_path_and_counts_as_a_problem() {
    let searched = vec![
        "/app/engines/boris-migration-lab".to_string(),
        "/usr/bin/boris-migration-lab".to_string(),
    ];
    let m = module(Facts {
        lab: Lab {
            state: LabState::Absent {
                searched: searched.clone(),
            },
            pin: lab_pin(),
            candidates: vec![
                (
                    EngineSource::Bundled,
                    "/app/engines/boris-migration-lab".into(),
                ),
                (EngineSource::Path, "/usr/bin/boris-migration-lab".into()),
            ],
        },
        ..Facts::default()
    });
    let r = rows(&m, "lab");
    assert_eq!(r[0].title, "boris-migration-lab not found");
    assert_eq!(r[0].detail, "2 searched");
    assert_eq!(r[0].rail, Some(Tone::Error));
    assert_eq!(m.nav().items[1].count, Some(1));
    let search = m.reading("lab.search");
    let paths: Vec<_> = search.lines.iter().map(|l| l.text.as_str()).collect();
    for path in searched {
        assert!(paths.contains(&path.as_str()), "{paths:?}");
    }
}

#[test]
fn a_lab_pin_mismatch_names_found_and_want_without_marking_the_engine_bad() {
    let m = module(Facts {
        lab: Lab {
            state: LabState::Mismatch {
                found: "boris-migration-lab/0.8.0".into(),
                want: "boris-migration-lab/0.8.1".into(),
                path: "/usr/local/bin/boris-migration-lab".into(),
                source: "PATH".into(),
            },
            pin: lab_pin(),
            candidates: vec![(
                EngineSource::Path,
                "/usr/local/bin/boris-migration-lab".into(),
            )],
        },
        ..Facts::default()
    });
    let r = rows(&m, "lab");
    assert_eq!(r[0].title, "boris-migration-lab/0.8.0");
    assert_eq!(r[0].detail, "pinned boris-migration-lab/0.8.1");
    assert_eq!(r[0].rail, Some(Tone::Warn));
    let pin = r.iter().find(|r| r.key == "lab.pin").unwrap();
    assert_eq!(pin.badge, Some(Chip::new("differs", Tone::Warn)));
    assert!(m.nav().items[0].count.is_none(), "engine stays unaffected");
    assert_eq!(m.nav().items[1].count, Some(3));
}

fn content_audit_pin() -> Pin {
    Pin {
        version: "boris-content-audit/0.2.0".into(),
        vcs_revision: "e19720429e13f799434d13c6b03f1047d8db3438".into(),
    }
}

fn content_audit(state: ContentAuditState) -> ContentAudit {
    ContentAudit {
        state,
        pin: content_audit_pin(),
        candidates: vec![(
            EngineSource::Path,
            "/opt/homebrew/bin/boris-content-audit".into(),
        )],
        grammar_pin: "v2026.11.0".into(),
        platforms: "macOS and Linux only at the pin; Windows unsupported".into(),
        content_root: Some("content".into()),
    }
}

#[test]
fn a_located_content_audit_shows_pin_platform_and_evidence_health() {
    let mut facts = Facts {
        content_audit: content_audit(ContentAuditState::Located {
            tool_id: "boris-content-audit/0.2.0".into(),
            source: "PATH".into(),
            path: "/opt/homebrew/bin/boris-content-audit".into(),
            build_info_raw: Some(r#"{"format":"boris-content-audit-build-info"}"#.into()),
        }),
        ..Facts::default()
    };
    facts.store.content_audit = Some(ContentAuditHealth {
        runs: Some(4),
        unreadable_runs: 1,
        interrupted: 1,
        finished: 2,
        intact: 1,
        superseded: 1,
        corrupt: 1,
        missing: 1,
        report_bytes: 2048,
        report_entries: 9,
        latest: Some(ContentAuditLatestRun {
            run_id: "2026-12-04T20-00-00Z-abcd".into(),
            lifecycle: ContentAuditRunLifecycle::Finished,
            report_state: ContentAuditReportState::Corrupt,
            exit: Some("completed with selected findings (exit 1)".into()),
            duration_ms: Some(42),
            missing: vec!["report-v2.json".into()],
            problems: vec!["unexpected file junk.txt".into()],
        }),
        retention_max_runs: 32,
        retention_max_report_bytes: 256 * 1024 * 1024,
        retention_max_run_report_bytes: 64 * 1024 * 1024,
        retention_max_entries: 4096,
        ..ContentAuditHealth::default()
    });
    let m = module(facts);
    let r = rows(&m, "content-audit");
    let keys: Vec<_> = r.iter().map(|r| r.key.as_str()).collect();
    for key in [
        "content-audit.status",
        "content-audit.path",
        "content-audit.source",
        "content-audit.version",
        "content-audit.build-info",
        "content-audit.pin",
        "content-audit.platforms",
        "content-audit.search",
        "content-audit.evidence.runs",
        "content-audit.evidence.latest",
        "content-audit.evidence.retention",
    ] {
        assert!(keys.contains(&key), "{keys:?}");
    }
    assert_eq!(r[0].title, "boris-content-audit/0.2.0");
    assert_eq!(r[0].badge, Some(Chip::new("OK", Tone::Ok)));
    let pin = r.iter().find(|r| r.key == "content-audit.pin").unwrap();
    assert_eq!(pin.badge, Some(Chip::new("match", Tone::Ok)));
    let runs = r
        .iter()
        .find(|r| r.key == "content-audit.evidence.runs")
        .unwrap();
    assert_eq!(runs.detail, "4 runs");
    assert_eq!(runs.badge, Some(Chip::new("degraded", Tone::Warn)));
    let reading = m.reading("content-audit.evidence.latest");
    for text in [
        "completed with selected findings (exit 1)",
        "report-v2.json",
        "unexpected file junk.txt",
    ] {
        assert!(reading.lines.iter().any(|l| l.text == text), "{reading:?}");
    }
    let retention = m.reading("content-audit.evidence.retention");
    assert!(
        retention
            .lines
            .iter()
            .any(|l| l.text.contains("at most 32 runs")),
        "{retention:?}"
    );
}

#[test]
fn absent_and_mismatched_content_audit_are_distinct_doctor_states() {
    let absent = module(Facts {
        content_audit: content_audit(ContentAuditState::Absent {
            searched: vec!["/missing/boris-content-audit".into()],
        }),
        ..Facts::default()
    });
    let row = rows(&absent, "content-audit").remove(0);
    assert_eq!(row.title, "boris-content-audit not found");
    assert_eq!(row.rail, Some(Tone::Error));

    let mismatch = module(Facts {
        content_audit: content_audit(ContentAuditState::Mismatch {
            found: "boris-content-audit/0.1.0".into(),
            want: "boris-content-audit/0.2.0".into(),
            path: "/opt/homebrew/bin/boris-content-audit".into(),
            source: "PATH".into(),
        }),
        ..Facts::default()
    });
    let mismatch_rows = rows(&mismatch, "content-audit");
    assert_eq!(mismatch_rows[0].title, "boris-content-audit/0.1.0");
    assert_eq!(mismatch_rows[0].rail, Some(Tone::Warn));
    let pin = mismatch_rows
        .iter()
        .find(|r| r.key == "content-audit.pin")
        .unwrap();
    assert_eq!(pin.badge, Some(Chip::new("differs", Tone::Warn)));

    let mut root_input = content_audit(ContentAuditState::NoWorkspace);
    root_input.content_root = Some(".".into());
    let m = module(Facts {
        content_audit: root_input,
        ..Facts::default()
    });
    let row = rows(&m, "content-audit")
        .into_iter()
        .find(|r| r.key == "content-audit.workspace")
        .unwrap();
    assert_eq!(row.detail, ".");
    assert_eq!(row.badge, Some(Chip::new("unsupported", Tone::Error)));
}

#[test]
fn imports_rows_disclose_empty_degraded_and_review_log_health() {
    let mut facts = Facts {
        store: Store {
            root: Some("/ws".into()),
            namespaces: vec![Namespace {
                name: "imports".into(),
                dir: ".cv/imports".into(),
                supported: 1,
                stamp: Stamp::Version(1),
                lock: None,
                index: None,
                error: None,
            }],
            imports: Some(ImportsHealth {
                runs: Some(3),
                unreadable_runs: 1,
                review_lines: 5,
                undecodable_review_lines: 1,
                unsupported_review_lines: 1,
                torn_review_bytes: 7,
                ..ImportsHealth::default()
            }),
            content_audit: None,
        },
        ..Facts::default()
    };
    let m = module(facts.clone());
    let r = rows(&m, "store");
    let by = |k: &str| r.iter().find(|r| r.key == k).unwrap().clone();
    assert_eq!(
        by("store.ns.imports").badge,
        Some(Chip::new("current", Tone::Ok))
    );
    assert_eq!(by("store.imports.runs").detail, "3 runs");
    assert_eq!(
        by("store.imports.runs").badge,
        Some(Chip::new("degraded", Tone::Warn))
    );
    assert_eq!(by("store.imports.review").detail, "5 lines");
    assert_eq!(
        by("store.imports.review").badge,
        Some(Chip::new("degraded", Tone::Warn))
    );
    let reading = m.reading("store.imports.review");
    for text in ["1", "7"] {
        assert!(reading.lines.iter().any(|l| l.text == text), "{reading:?}");
    }
    assert_eq!(
        m.nav()
            .items
            .iter()
            .find(|i| i.key == "store")
            .and_then(|i| i.count),
        Some(2)
    );

    facts.store.imports = Some(ImportsHealth {
        runs: Some(0),
        ..ImportsHealth::default()
    });
    let m = module(facts);
    let r = rows(&m, "store");
    let runs = r.iter().find(|r| r.key == "store.imports.runs").unwrap();
    assert_eq!(runs.detail, "none");
    assert_eq!(runs.badge, None);
}

#[test]
fn store_rows_disclose_stamps_locks_and_index() {
    let m = module(Facts {
        store: Store {
            root: Some("/ws".into()),
            namespaces: vec![
                Namespace {
                    name: "research".into(),
                    dir: ".cv/research".into(),
                    supported: 1,
                    stamp: Stamp::Version(1),
                    lock: Some(Lock {
                        path: ".cv/research.writer.lock".into(),
                        holder: LockHolder::OtherProcess,
                    }),
                    index: Some("/data/research/index.sqlite".into()),
                    error: None,
                },
                Namespace {
                    name: "ledger".into(),
                    dir: ".cv/ledger".into(),
                    supported: 1,
                    stamp: Stamp::Version(4),
                    lock: None,
                    index: None,
                    error: None,
                },
            ],
            imports: None,
            content_audit: None,
        },
        ..Facts::default()
    });
    let r = rows(&m, "store");
    let by = |k: &str| r.iter().find(|r| r.key == k).unwrap().clone();
    assert_eq!(
        by("store.ns.research").badge,
        Some(Chip::new("current", Tone::Ok))
    );
    assert_eq!(by("store.lock.research").detail, "another process");
    assert_eq!(
        by("store.index.research").title,
        "/data/research/index.sqlite"
    );
    assert_eq!(
        by("store.ns.ledger").badge,
        Some(Chip::new("too new", Tone::Error))
    );
    assert_eq!(
        m.nav()
            .items
            .iter()
            .find(|i| i.key == "store")
            .and_then(|i| i.count),
        Some(2)
    );
}

#[test]
fn the_fatal_row_carries_its_diagnostics_into_the_inspector() {
    let mut m = module(Facts::default());
    m.ingest(&engine(
        "s",
        0,
        EngineEvent::BuildFailed {
            phase: BuildPhase::Rebuild,
            diagnostics: vec![diag("EPARENTMISSING")],
            recoverable: false,
        },
    ));
    let row = rows(&m, "watch")
        .into_iter()
        .find(|r| r.key == "watch.fatal")
        .unwrap();
    assert_eq!(row.detail, "1 diagnostic");
    assert_eq!(
        m.inspector("watch.fatal").diagnostics[0].code,
        "EPARENTMISSING"
    );
    assert!(
        m.reading("watch.fatal")
            .lines
            .iter()
            .any(|l| l.text == "EPARENTMISSING: index.md:2:3: unknown key")
    );
}

#[test]
fn missing_oliver_is_a_research_problem_with_the_exact_recovery_command() {
    let mut m = module(Facts {
        oliver: Oliver {
            state: OliverState::Absent {
                searched: vec!["/opt/bin/oliver".into()],
            },
            pin: test_oliver_pin(),
            candidates: vec![(EngineSource::Path, "/opt/bin/oliver".into())],
        },
        ..Facts::default()
    });
    let rows = rows(&m, "research");
    let status = rows
        .iter()
        .find(|r| r.key == "research.oliver.status")
        .unwrap();
    assert_eq!(status.title, "Oliver not found");
    assert_eq!(
        status.badge.as_ref().map(|b| b.text.as_str()),
        Some("absent")
    );
    let reading = m.reading("research.oliver.recovery");
    assert!(
        reading
            .lines
            .iter()
            .any(|l| l.text == OLIVER_RECOVERY_COMMAND && l.mono),
        "{reading:?}"
    );
    assert!(
        m.commands().iter().any(|c| c.id == COPY_OLIVER_RECOVERY),
        "{:?}",
        m.commands()
    );
    let out = m.run(COPY_OLIVER_RECOVERY);
    assert!(
        out.iter()
            .any(|i| matches!(i, Intent::Copy(text) if text == OLIVER_RECOVERY_COMMAND)),
        "{out:?}"
    );
}

#[test]
fn a_located_oliver_reports_the_pin_and_hides_recovery_action() {
    let m = module(Facts {
        oliver: Oliver {
            state: OliverState::Located {
                version_line: "oliver 1.3.0 (commit 967bfdf428ff58b9b6e292d2f0d05184e929fb92)"
                    .into(),
                source: "bundled".into(),
                path: "/pkg/engines/oliver".into(),
            },
            pin: test_oliver_pin(),
            candidates: vec![(EngineSource::Bundled, "/pkg/engines/oliver".into())],
        },
        ..Facts::default()
    });
    let rows = rows(&m, "research");
    let pin = rows
        .iter()
        .find(|r| r.key == "research.oliver.pin")
        .unwrap();
    assert_eq!(pin.badge.as_ref().map(|b| b.text.as_str()), Some("match"));
    assert!(!m.commands().iter().any(|c| c.id == COPY_OLIVER_RECOVERY));
}

#[test]
fn the_support_bundle_leaves_out_paths_env_values_and_secret_fields() {
    let mut f = Facts {
        engine: located("/home/ana/bin/boris"),
        candidates: vec![
            (EngineSource::EnvOverride, "/home/ana/bin/boris".into()),
            (EngineSource::Path, "/usr/bin/boris".into()),
        ],
        probe: Some(Probe {
            os: "linux".into(),
            caps: EngineCaps::default(),
            native_watch: false,
            evidence: vec!["scratch at /home/ana/tmp/cv-probe".into()],
        }),
        redact: vec![
            ("/home/ana/work/site".into(), "<workspace>".into()),
            ("/home/ana".into(), "~".into()),
        ],
        ..Facts::default()
    };
    f.store.root = Some("/home/ana/work/site".into());
    f.store.namespaces.push(Namespace {
        name: "research".into(),
        dir: ".cv/research".into(),
        supported: 1,
        stamp: Stamp::Version(1),
        lock: None,
        index: Some("/home/ana/.local/share/capture-vector/k/research/index.sqlite".into()),
        error: Some("research silo already open (writer lock at \"/home/ana/work/site/.cv/research.writer.lock\")".into()),
    });
    f.store.imports = Some(ImportsHealth {
        runs: Some(2),
        review_lines: 1,
        ..ImportsHealth::default()
    });
    f.lab = Lab {
        state: LabState::Located {
            tool_id: "boris-migration-lab/0.8.1".into(),
            source: "CV_MIGRATION_LAB_BIN".into(),
            path: "/home/ana/bin/boris-migration-lab".into(),
        },
        pin: lab_pin(),
        candidates: vec![(
            EngineSource::EnvOverride,
            "/home/ana/bin/boris-migration-lab".into(),
        )],
    };
    f.content_audit = ContentAudit {
        state: ContentAuditState::Located {
            tool_id: "boris-content-audit/0.2.0".into(),
            source: "CV_CONTENT_AUDIT_BIN".into(),
            path: "/home/ana/bin/boris-content-audit".into(),
            build_info_raw: Some(r#"{"format":"boris-content-audit-build-info","schemaVersion":"1","vcsRevision":"e19720429e13f799434d13c6b03f1047d8db3438"}"#.into()),
        },
        pin: content_audit_pin(),
        candidates: vec![(
            EngineSource::EnvOverride,
            "/home/ana/bin/boris-content-audit".into(),
        )],
        grammar_pin: "v2026.11.0".into(),
        platforms: "macOS and Linux only at the pin; Windows unsupported".into(),
        content_root: Some("content".into()),
    };
    f.store.content_audit = Some(ContentAuditHealth {
        runs: Some(1),
        corrupt: 1,
        retention_max_runs: 32,
        ..ContentAuditHealth::default()
    });
    f.oliver = Oliver {
        state: OliverState::Mismatch {
            found: "oliver 1.2.0".into(),
            want: "oliver 1.3.0 (commit 967bfdf428ff58b9b6e292d2f0d05184e929fb92)".into(),
            path: "/home/ana/bin/oliver".into(),
            source: "CV_OLIVER_BIN".into(),
        },
        pin: test_oliver_pin(),
        candidates: vec![(EngineSource::EnvOverride, "/home/ana/bin/oliver".into())],
    };
    let text = bundle::render(&f, &WatchLog::default());
    assert!(!text.contains("/home/ana"), "{text}");
    assert!(!text.contains("/usr/bin"), "{text}");
    assert!(!text.contains("leak"), "{text}");
    assert!(
        text.contains("<workspace>/.cv/research.writer.lock"),
        "{text}"
    );
    assert!(text.contains("~/tmp/cv-probe"), "{text}");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["format"], bundle::FORMAT);
    assert_eq!(v["engine"]["binary"], "boris");
    assert_eq!(v["engine"]["source"], "Path");
    assert_eq!(v["engine"]["candidatesSearched"], 2);
    assert_eq!(v["engine"]["buildInfo"]["vcsRevision"], "ebe3ddc");
    assert_eq!(v["lab"]["state"], "located");
    assert_eq!(v["lab"]["binary"], "boris-migration-lab");
    assert_eq!(v["lab"]["source"], "CV_MIGRATION_LAB_BIN");
    assert_eq!(v["lab"]["pinMatches"], true);
    assert_eq!(v["contentAudit"]["state"], "located");
    assert_eq!(v["contentAudit"]["binary"], "boris-content-audit");
    assert_eq!(v["contentAudit"]["source"], "CV_CONTENT_AUDIT_BIN");
    assert_eq!(v["contentAudit"]["pinMatches"], true);
    assert_eq!(v["contentAudit"]["pin"]["borisGrammarPin"], "v2026.11.0");
    assert_eq!(v["contentAudit"]["evidence"]["runs"], 1);
    assert_eq!(v["contentAudit"]["evidence"]["reports"]["corrupt"], 1);
    assert_eq!(v["research"]["oliver"]["state"], "version-mismatch");
    assert_eq!(v["research"]["oliver"]["binary"], "oliver");
    assert_eq!(v["research"]["oliver"]["source"], "CV_OLIVER_BIN");
    assert_eq!(v["research"]["oliver"]["pinMatches"], false);
    assert_eq!(v["research"]["oliver"]["candidatesSearched"], 1);
    assert_eq!(v["store"]["namespaces"][0]["hasIndex"], true);
    assert_eq!(v["store"]["imports"]["runs"], 2);
    assert_eq!(v["store"]["imports"]["reviewLines"], 1);
}

#[test]
fn the_support_bundle_redacts_debug_escaped_engine_and_lab_paths() {
    let engine_path = r"C:\Users\redacted-user\tools\boris.exe";
    let lab_path = r"C:\Users\redacted-user\tools\boris-migration-lab.exe";
    let engine_debug = format!("{:?}", std::path::Path::new(engine_path));
    let lab_debug = format!("{:?}", std::path::Path::new(lab_path));
    let f = Facts {
        engine: EngineState::Failed {
            error: format!("spawn {engine_debug}: No such file or directory (os error 2)"),
        },
        candidates: vec![(EngineSource::EnvOverride, engine_path.into())],
        lab: Lab {
            state: LabState::Failed {
                error: format!("spawn {lab_debug}: No such file or directory (os error 2)"),
            },
            pin: lab_pin(),
            candidates: vec![(EngineSource::EnvOverride, lab_path.into())],
        },
        ..Facts::default()
    };

    let text = bundle::render(&f, &WatchLog::default());
    assert!(!text.contains("redacted-user"), "{text}");
    assert!(!text.contains(engine_debug.as_str()), "{text}");
    assert!(!text.contains(lab_debug.as_str()), "{text}");
    assert!(text.contains("<engine:boris.exe>"), "{text}");
    assert!(text.contains("<lab:boris-migration-lab.exe>"), "{text}");
}

#[test]
fn a_lab_pin_mismatch_preserves_its_locator_source_in_doctor_and_the_bundle() {
    let facts = Facts {
        lab: Lab {
            state: LabState::Mismatch {
                found: "boris-migration-lab/0.8.0".into(),
                want: "boris-migration-lab/0.8.1".into(),
                path: "/usr/local/bin/boris-migration-lab".into(),
                source: "PATH".into(),
            },
            pin: lab_pin(),
            candidates: vec![(
                EngineSource::Path,
                "/usr/local/bin/boris-migration-lab".into(),
            )],
        },
        ..Facts::default()
    };
    let m = module(facts.clone());

    let source = rows(&m, "lab")
        .into_iter()
        .find(|r| r.key == "lab.source")
        .expect("mismatch discloses where the refused binary was found");
    assert_eq!(source.detail, "PATH");
    let bundle = bundle::build(&facts, &WatchLog::default());
    assert_eq!(bundle["lab"]["source"], "PATH");
}

#[test]
fn rebuild_index_is_a_workspace_command_and_requests_reopen_for_maintenance() {
    let mut facts = Facts::default();
    facts.store.root = Some("/workspace".into());
    let mut m = module(facts);
    let cmds = m.commands();
    assert!(
        cmds.iter().any(|c| c.id == "doctor.rebuild-index"),
        "{cmds:?}"
    );
    let intents = m.run("doctor.rebuild-index");
    assert_eq!(intents.len(), 2, "{intents:?}");
    assert_eq!(intents[1], Intent::RebuildIndexes);

    let mut wb = Workbench::new(Registry::default());
    wb.session.workspace = Some(std::path::PathBuf::from("/workspace"));
    wb.apply(intents[1].clone());
    assert_eq!(
        wb.requests,
        vec![ShellRequest::OpenWorkspace(std::path::PathBuf::from(
            "/workspace"
        ))]
    );
    assert!(wb.take_index_rebuild_request());
    assert!(!wb.take_index_rebuild_request());
}

#[test]
fn opening_doctor_and_copying_the_bundle_refresh_store_facts() {
    let initial = Store {
        root: Some("/workspace".into()),
        imports: Some(ImportsHealth {
            runs: Some(0),
            ..ImportsHealth::default()
        }),
        ..Store::default()
    };
    let refreshed = Store {
        root: Some("/workspace".into()),
        imports: Some(ImportsHealth {
            runs: Some(1),
            ..ImportsHealth::default()
        }),
        ..Store::default()
    };
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let probe_calls = calls.clone();
    let feed = Feed::with_store_probe(move || {
        probe_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        refreshed.clone()
    });
    feed.update(|f| f.store = initial);
    install(feed);

    let mut wb = Workbench::new(Registry::with_all());
    wb.run_command("shell.doctor");
    let m = wb.registry.get(wb.active).unwrap();
    let rows: Vec<_> = (0..m.list_len(Some("store")))
        .map(|i| m.row(Some("store"), i))
        .collect();
    assert_eq!(
        rows.iter()
            .find(|r| r.key == "store.imports.runs")
            .map(|r| r.detail.as_str()),
        Some("1 run")
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    wb.run_command(COPY_BUNDLE);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    let [ShellRequest::Copy(text)] = wb.requests.as_slice() else {
        panic!("{:?}", wb.requests);
    };
    let bundle: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(bundle["store"]["imports"]["runs"], 1);
}

#[test]
fn copy_bundle_puts_the_bundle_on_the_clipboard() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.run_command(COPY_BUNDLE);
    let [ShellRequest::Copy(text)] = wb.requests.as_slice() else {
        panic!("{:?}", wb.requests);
    };
    assert!(text.contains(bundle::FORMAT));
    assert!(
        wb.chrome.status.starts_with("Support bundle copied"),
        "{}",
        wb.chrome.status
    );
}

#[test]
fn shell_doctor_opens_doctor_on_the_engine_verdict() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.run_command("shell.doctor");
    let m = wb.registry.get(wb.active).unwrap();
    assert_eq!(m.spec().id, ID);
    assert_eq!(wb.active_nav(), Some("engine"));
    assert_eq!(wb.selected_key(), Some("engine.status"));
    let ids: Vec<_> = wb.commands().into_iter().map(|c| c.id).collect();
    assert!(ids.contains(&"shell.doctor".to_string()));
    assert!(ids.contains(&COPY_BUNDLE.to_string()));
    assert!(!ids.contains(&"shell.goto.doctor".to_string()));
}

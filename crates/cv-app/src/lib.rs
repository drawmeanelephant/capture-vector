//! cv-app — composition root. Wires engine/store ports into the shell
//! (`cv_model::workbench`) and hands it to `cv_widgets::app::run`. No
//! rune import here; scenes are shared by the binary and golden tests.

pub mod audit;
pub mod build_info;
pub mod content_audit;
pub mod content_audit_policy;
pub mod dialogs;
pub mod doctor;
pub mod editor;
mod file_identity;
pub mod live;
pub mod logging;
pub mod migrate;
pub mod new_workspace;
mod open_lane;
pub mod pages;
pub mod publish;
pub mod slots;
pub mod snapshot;
pub mod verbs;
pub mod workspace;

use cv_core::engine::{Engine, Verb};
use cv_core::events::shell::DegradedReason;
use cv_core::events::{Envelope, EventId};
use cv_fixtures::stub_engine::StubEngine;
use cv_model::module::{
    GraphProjection, GraphProjectionAvailability, PageRecord, ProjectSnapshot, Registry,
};
use cv_model::modules::doctor::{EngineState, LockHolder};
use cv_model::status::StatusNotice;
use cv_model::theme::Mode;
use cv_model::workbench::{FnEffect, Workbench};
use cv_store::docs::{DiskStore, EphemeralStore};
use cv_widgets::app::{Launch, Scene};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use workspace::RecentList;

mod research;

/// Corpus the canary replays (`fixtures/captures/<corpus>/watch/session.ndjson`).
pub const CANARY_CORPUS: &str = "happy";

pub fn init() -> Workbench {
    init_with(Box::new(publish::DiskPort::ephemeral()))
}

/// [`init`] with `publish` as the Publish module's port.
pub fn init_with_publish(publish: Box<dyn cv_model::modules::publish::PublishPort>) -> Workbench {
    init_with(publish)
}

fn init_with(publish: Box<dyn cv_model::modules::publish::PublishPort>) -> Workbench {
    init_ports(publish, Box::new(migrate::DiskPort::none()))
}

fn init_ports(
    publish: Box<dyn cv_model::modules::publish::PublishPort>,
    migrate: Box<dyn cv_model::modules::migrate::MigratePort>,
) -> Workbench {
    cv_model::modules::audit::install(Box::new(audit::DiskPort::ephemeral()));
    cv_model::modules::audit::install_policy(Box::new(content_audit_policy::DiskPort::ephemeral()));
    cv_model::modules::publish::install(publish);
    cv_model::modules::engine::detach();
    cv_model::modules::migrate::install(migrate);
    doctor::install(None, None);
    // The journal store is ephemeral until `open_workspace` binds the
    // on-disk `.cv/store/` sidecar for the project.
    Workbench::new(Registry::with_all()).with_store(Box::new(EphemeralStore::new()))
}

/// A publish ledger that cannot be trusted is disclosed like any other
/// corrupt sidecar store.
fn publish_warning(port: &publish::DiskPort) -> Option<String> {
    port.error()
        .map(|e| format!("publish ledger unreadable: {e}"))
}

/// Valid journal records still load when neighbors are undecodable or
/// unsupported; the skipped evidence is a degraded-open warning, not a
/// reason to hide the whole store.
fn journal_scan_warning(report: &cv_store::docs::Report) -> Option<String> {
    let bad = report.scan.undecodable + report.scan.unsupported;
    (bad > 0).then(|| format!("shell journal skipped {bad} undecodable or unsupported line(s)"))
}

/// Locate the engine, start its watch session into the shell's sink.
/// Engine-absent is disclosed, never fatal.
pub fn attach_engine(wb: &mut Workbench, engine: &dyn Engine) {
    attach_engine_tapped(wb, engine, |_| {});
}

fn attach_engine_tapped(
    wb: &mut Workbench,
    engine: &dyn Engine,
    mut tap: impl FnMut(&Envelope) + Send + 'static,
) {
    match engine.locate() {
        Ok(_) => {
            let mut forward = cv_widgets::editor::host::tee_builds(wb.sink());
            let watch = engine.watch(Box::new(move |e| {
                tap(&e);
                forward(e);
            }));
            match watch {
                Ok(h) => wb.attach_watch(h),
                Err(_) => wb.disclose(DegradedReason::WatchDead),
            }
        }
        Err(_) => wb.disclose(DegradedReason::EngineAbsent),
    }
    wb.drain();
}

/// Every captured broken corpus; each gets a Pages golden.
pub const BROKEN: &[&str] = &[
    "broken-duplicate-id",
    "broken-frontmatter",
    "broken-parent",
    "broken-textile",
    "broken-wikilink",
];

/// Native boot runs after a `--scene` has set up its own project; it
/// only opens the canary corpus when nothing is loaded yet.
pub fn boot(wb: &mut Workbench) {
    if wb.app.snapshot_epoch == 0 {
        let _ = open_corpus(wb, CANARY_CORPUS);
    }
    editor::open_from_env(wb, None);
}

/// Where an opened workspace finds its engine and keeps its recent list.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceEnv {
    /// `None`: the production chain (`CV_BORIS_BIN` → bundled → PATH →
    /// sibling) rooted at the workspace.
    pub locator: Option<cv_engine::locate::Locator>,
    /// Same meaning for `boris-migration-lab`; tests inject a fake lab here
    /// rather than mutating process-wide environment variables.
    pub lab_locator: Option<cv_engine::locate::Locator>,
    /// Same meaning for `boris-content-audit`.
    pub content_audit_locator: Option<cv_engine::locate::Locator>,
    /// Same meaning for pinned Oliver; tests inject a fake/missing locator.
    pub oliver_locator: Option<cv_engine::locate::Locator>,
    pub recent_file: Option<PathBuf>,
}

impl WorkspaceEnv {
    pub fn native() -> Self {
        Self {
            locator: None,
            lab_locator: None,
            content_audit_locator: None,
            oliver_locator: None,
            recent_file: workspace::config_dir().map(|d| d.join(workspace::RECENT_FILE)),
        }
    }
    pub fn recent(&self) -> RecentList {
        RecentList::load(self.recent_file.clone())
    }
}

/// Wall clock for research records (ms since the Unix epoch).
struct SystemClock;

impl cv_core::sys::Clock for SystemClock {
    fn now(&self) -> cv_core::sys::Timestamp {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        cv_core::sys::Timestamp(ms)
    }
}

/// Open `root` as the workspace: Research persists under `root/.cv/`,
/// module state resets, the recent list is updated, and the engine boots
/// after the prepared state applies. Every blocking open/scan/rebuild runs
/// on a `cv-workspace-open` worker whose `JoinHandle` is returned (tests
/// join it, then drain to apply the effect; the engine boot itself runs
/// detached and converges through inbox messages). `None` when the root
/// does not open or the thread cannot start. Runs on a boot/command path,
/// never inside a frame.
pub fn open_workspace(
    wb: &mut Workbench,
    root: PathBuf,
    env: &WorkspaceEnv,
) -> Option<JoinHandle<()>> {
    let rebuild_indexes = wb.take_index_rebuild_request();
    let root = match workspace::normalize(&root) {
        Ok(r) if r.is_dir() => {
            logging::info(
                "workspace_open",
                &[("root", serde_json::json!(r.display().to_string()))],
            );
            r
        }
        _ => {
            logging::warn(
                "workspace_rejected",
                &[
                    ("root", serde_json::json!(root.display().to_string())),
                    ("reason", serde_json::json!("not a folder")),
                ],
            );
            wb.outcome_status(format!(
                "cannot open workspace {}: not a folder",
                root.display()
            ));
            return None;
        }
    };
    let editors = wb
        .windows
        .companions
        .iter()
        .filter(|c| c.module == cv_widgets::editor::MODULE)
        .count();
    if editors > 0 {
        logging::warn(
            "workspace_switch_blocked",
            &[("editors", serde_json::json!(editors))],
        );
        wb.outcome_status(format!(
            "close {editors} editor window(s) before opening {}",
            root.display()
        ));
        return None;
    }
    if let Some(previous) = wb.session.workspace.as_ref() {
        if let Some(slot) = slots::slot_for(previous) {
            slot.retire_verbs();
        }
        if let Some(sched) = slots::scheduler_for(previous) {
            sched.stop_watch();
        }
    }
    wb.stop_watch();
    // Release the previous workspace's modules now, on the caller's
    // thread: dropping the registry frees every installed `.cv` port and
    // writer lock so the open worker below does not race its own
    // predecessor's locks. Clearing the outcome-ownership key keeps
    // workspace-stable outcomes arriving during the window held for their
    // owner; the apply effect installs the new key before they re-merge.
    wb.registry = Registry::default();
    wb.session.workspace_key = None;
    // Unbind the previous store now, on the caller's thread: dropping its
    // channel marks the store actor closing so a same-root reopen can
    // serialize the writer-lock handoff on the open worker below instead
    // of self-reporting Locked. Journaled evidence stays out of the wrong
    // project's `.cv/` if the open then fails.
    wb.set_store(Box::new(EphemeralStore::new()));
    let generation = wb.next_open_gen();
    let latest = wb.open_gen_shared();
    let slot = slots::slot_or_register(&root);
    let input = snapshot::content_input(&root);
    let inbox = wb.inbox();
    let locator = env.locator.clone();
    let lab_locator = env.lab_locator.clone();
    let content_audit_locator = env.content_audit_locator.clone();
    let oliver_locator = env.oliver_locator.clone();
    let recent_file = env.recent_file.clone();

    // The worker owns every blocking open/scan/rebuild, serialized on the
    // root's open lane so same-root opens never compete for `.cv` writer
    // locks. A generation superseded before it parks drops on the worker;
    // a parked one is dropped by the next lane holder. When preparation
    // finishes it sends one effect; the UI applies the state transition
    // without ever rendezvous-waiting on that worker.
    std::thread::Builder::new()
        .name("cv-workspace-open".into())
        .spawn(move || {
            let lane = open_lane::for_root(&root);
            let _hold = lane.hold();
            lane.drop_stale();
            let opened_empty = workspace::no_user_entries(&root);
            if latest.load(std::sync::atomic::Ordering::SeqCst) != generation {
                return;
            }
            let research = if rebuild_indexes {
                cv_notes::disk::open_rebuilding_index(
                    &root,
                    cv_core::id::AccountId("local".into()),
                    Box::new(SystemClock),
                )
            } else {
                cv_notes::disk::open(
                    &root,
                    cv_core::id::AccountId("local".into()),
                    Box::new(SystemClock),
                )
            };
            let mut opened = doctor::StoreOpen::default();
            let mut research_opened = false;
            let (research_ok, research_err) = match research {
                Ok((r, report)) => {
                    research_opened = true;
                    opened.research.lock = Some(LockHolder::ThisWindow);
                    let bad = report.notes.undecodable + report.provenance.undecodable;
                    (
                        Some(r),
                        (bad > 0)
                            .then(|| format!("research journal skipped {bad} undecodable line(s)")),
                    )
                }
                Err(e) => {
                    if matches!(e, cv_notes::disk::DiskError::Locked(_)) {
                        opened.research.lock = Some(LockHolder::OtherProcess);
                    }
                    opened.research.error = Some(e.to_string());
                    (None, Some(format!("research notes not persisted: {e}")))
                }
            };
            let (audit_ok, audit_err) = match audit::DiskPort::open(&root) {
                Ok(p) => {
                    opened.audit.lock = Some(LockHolder::ThisWindow);
                    (Some(p), None)
                }
                Err(e) => {
                    if matches!(e, cv_store::audit::Error::Locked(_)) {
                        opened.audit.lock = Some(LockHolder::OtherProcess);
                    }
                    opened.audit.error = Some(e.to_string());
                    (None, Some(e.to_string()))
                }
            };
            let mut rebuild_errors = Vec::new();
            if rebuild_indexes {
                if !research_opened {
                    rebuild_errors.push(format!(
                        "research: {}",
                        opened.research.error.as_deref().unwrap_or("open failed")
                    ));
                }
                if let Err(e) = cv_ledger::LedgerIndex::rebuild_from_journal(&root) {
                    rebuild_errors.push(format!("ledger: {e}"));
                }
            }
            let publish = publish::DiskPort::writable(
                &root,
                publish::write::Writer {
                    engine: Box::new(live::SlotEngine(slot.clone())),
                    rules: Box::new(publish::write::AuditRules::shipped()),
                    clock: Box::new(SystemClock),
                    ids: Box::new(cv_core::sys::SeqIdGen::new("run")),
                },
            );
            let publish_err = publish_warning(&publish);
            opened.ledger.error = publish.error().map(str::to_string);
            let (journal_ok, journal_err) = match if rebuild_indexes {
                DiskStore::open_rebuilding_index(&root)
            } else {
                DiskStore::open(&root)
            } {
                Ok((store, report)) => {
                    opened.journal.lock = Some(LockHolder::ThisWindow);
                    (Some(store), journal_scan_warning(&report))
                }
                Err(e) => {
                    if matches!(e, cv_store::docs::Error::Locked(_)) {
                        opened.journal.lock = Some(LockHolder::OtherProcess);
                    }
                    opened.journal.error = Some(e.to_string());
                    (None, Some(format!("shell journal not persisted: {e}")))
                }
            };
            let oliver_renderer =
                research::ProductionOliver::locate(&root, oliver_locator.as_ref());
            let lab = migrate::locate_detailed(&root, lab_locator.as_ref());
            let content_audit =
                doctor::locate_content_audit_detailed(&root, content_audit_locator.as_ref());
            let migrate_port = migrate::DiskPort::open(&root, lab.state.clone());
            let feed = doctor::feed_for(Some(&root), Some(&opened));
            feed.update(|f| {
                f.store = doctor::store(&root, &opened);
                f.lab.state = lab.state.clone();
                f.lab.candidates = lab.candidates.clone();
                f.content_audit.state = content_audit.state.clone();
                f.content_audit.candidates = content_audit.candidates.clone();
                f.content_audit.content_root = Some(input.clone());
            });
            let mut cfg = cv_engine::EngineConfig::new(&root);
            cfg.content_input = input.clone().into();
            if let Some(l) = &locator {
                cfg.locator = l.clone();
            }
            feed.update(|f| {
                f.engine = EngineState::Locating;
                f.candidates = doctor::candidates(&cfg.locator);
            });
            if !root.join("boris.json").is_file() && input != "." {
                cfg.watch_args = vec!["--input".into(), input.clone()];
            }
            let mut recent = RecentList::load(recent_file);
            recent.push(&root);
            if let Err(e) = recent.save() {
                logging::warn(
                    "recent_save_failed",
                    &[("error", serde_json::json!(e.to_string()))],
                );
            }
            let recent_entries = recent.entries.clone();
            let warnings: Vec<String> = [
                research_err,
                audit_err.map(|e| format!("finding snoozes not persisted: {e}")),
                publish_err,
                journal_err,
            ]
            .into_iter()
            .flatten()
            .collect();
            let warning = (!warnings.is_empty()).then(|| warnings.join(" · "));
            let notice = rebuild_indexes.then(|| {
                if rebuild_errors.is_empty() {
                    "indexes rebuilt from .cv JSONL (research, ledger)".to_string()
                } else {
                    format!("index rebuild failed: {}", rebuild_errors.join("; "))
                }
            });
            let prepared = open_lane::Prepared::new(
                generation,
                &latest,
                research_ok,
                audit_ok,
                publish,
                journal_ok,
                migrate_port,
            );
            if latest.load(std::sync::atomic::Ordering::SeqCst) != generation {
                return;
            }
            lane.park(prepared);
            let effect_lane = lane.clone();
            let effect_root = root.clone();
            let effect_input = input.clone();
            let effect = FnEffect::new(move |wb: &mut Workbench| {
                if !wb.open_current(generation) {
                    return;
                }
                let Some(prepared) = effect_lane.take(generation) else {
                    return;
                };
                cv_model::modules::doctor::install(feed.clone());
                cv_model::modules::engine::install(Box::new(live::SlotVerbs(slot.clone())));
                cv_model::modules::pages::install_in(
                    Box::new(pages::WorkspacePages::new(&effect_root, slot.clone())),
                    &effect_input,
                );
                if let Some(r) = prepared.research {
                    let inside = workspace::normalize(&effect_root.join(&effect_input))
                        .is_ok_and(|p| p.starts_with(&effect_root));
                    let port = if inside {
                        r.port.with_writer(Box::new(live::SlotEngine(slot.clone())))
                    } else {
                        r.port
                    };
                    cv_model::modules::research::install_renderer(Box::new(oliver_renderer));
                    cv_model::modules::research::install_in(
                        Box::new(port),
                        r.notebook,
                        &effect_input,
                    );
                }
                if let Some(p) = prepared.audit {
                    cv_model::modules::audit::install(Box::new(p));
                } else {
                    cv_model::modules::audit::install(Box::new(audit::DiskPort::ephemeral()));
                }
                cv_model::modules::audit::install_policy(Box::new(
                    content_audit_policy::DiskPort::workspace_with_control(
                        effect_root.clone(),
                        content_audit_policy::control_from_doctor_state(
                            &effect_root,
                            &content_audit.state,
                        ),
                    ),
                ));
                cv_model::modules::publish::install(Box::new(prepared.publish));
                wb.set_store(Box::new(EphemeralStore::new()));
                if let Some(store) = prepared.journal {
                    wb.set_store(Box::new(store));
                }
                cv_model::modules::migrate::install(Box::new(prepared.migrate));
                wb.reset_project(workspace_registry());
                wb.session.workspace_opened_empty = opened_empty;
                let status_operation = wb.begin_status_operation();
                wb.session.workspace_key = Some(slots::workspace_key(&effect_root));
                wb.session.workspace = Some(effect_root.clone());
                show(wb, "pages");
                if let Some(w) = &warning {
                    wb.disclose(DegradedReason::StoreCorrupt);
                    // Storage degradation is evidence carried by the engine boot status;
                    // classing it as a completed operation would make it sticky across
                    // the reopen that clears it.
                    wb.set_status_notice(StatusNotice::operation_evidence(
                        status_operation,
                        w.clone(),
                    ));
                } else {
                    wb.set_status_notice(StatusNotice::operation_progress(
                        status_operation,
                        format!("Opening workspace {}…", effect_root.display()),
                    ));
                }
                wb.session.recent = recent_entries;
                let _engine_boot = live::spawn(live::EngineBoot {
                    cfg,
                    slot,
                    inbox: wb.inbox(),
                    warning,
                    notice,
                    doctor: feed,
                    status_operation: Some(status_operation),
                });
            });
            inbox.send(cv_model::workbench::Inbound::Effect(Box::new(effect)));
        })
        .ok()
}

/// Native boot: `--project` → `CV_PROJECT` → most recent workspace. With
/// none, see [`boot_without_workspace`]. A `--scene` that loaded its own project is left alone.
pub fn native_boot(wb: &mut Workbench) {
    native_boot_from(wb, std::env::args().skip(1));
}

/// [`native_boot`] with the process arguments supplied by the caller, so a
/// test can drive the `--project` chain in-process instead of spawning a
/// subprocess for the process-wide args. Hidden: tests only.
#[doc(hidden)]
pub fn native_boot_from(wb: &mut Workbench, args: impl IntoIterator<Item = String>) {
    let mut boot_root = None;
    if wb.app.snapshot_epoch == 0 {
        let env = WorkspaceEnv::native();
        let _inventory = new_workspace::probe_archetypes(wb, &env);
        let recent = env.recent();
        wb.session.recent = recent.entries.clone();
        wb.new_parent = recent
            .entries
            .iter()
            .find_map(|p| p.parent().map(Path::to_path_buf))
            .or_else(workspace::home_dir);
        let pick = workspace::resolve(
            workspace::project_arg(args),
            workspace::project_env(),
            &recent,
        );
        match pick {
            Some(root) => {
                open_workspace(wb, root.clone(), &env);
                boot_root = Some(root);
            }
            None => {
                logging::info("workspace_none", &[]);
                boot_without_workspace(wb, demo_available());
            }
        }
    }
    editor::open_from_env(wb, boot_root.as_deref());
}

/// The fixture demo reads the build checkout's `fixtures/`; an installed
/// package has none.
pub fn demo_available() -> bool {
    cv_fixtures::fixtures_root().join("MANIFEST.toml").is_file()
}

/// No workspace picked: show the fixture demo when the checkout is
/// present, otherwise an empty workbench. Either way, say how to open one.
pub fn boot_without_workspace(wb: &mut Workbench, demo: bool) {
    let how = "Open workspace… (mod+shift+O) or launch with --project <dir>.";
    if demo {
        let _ = open_corpus(wb, CANARY_CORPUS);
        wb.bookkeeping_status(format!(
            "No workspace open — showing the fixture demo. {how}"
        ));
    } else {
        cv_model::modules::engine::detach();
        wb.session.workspace_key = None;
        wb.reset_project(workspace_registry());
        wb.bookkeeping_status(format!("No workspace open. {how}"));
    }
}

/// `CV_DEBUG=1` keeps the demo module in every workspace.
pub fn debug_enabled() -> bool {
    std::env::var_os("CV_DEBUG").is_some_and(|v| v == "1")
}

/// Modules for anything but the fixture demo. The demo's "Simulate: …"
/// verbs raise real-looking banners for fake failures, so a real
/// workspace only gets them under [`debug_enabled`]. Demo sorts last
/// (`Slot::Extra`), so core `mod+1…9` numbering is the same either way.
pub fn workspace_registry() -> Registry {
    let mut r = Registry::with_all();
    if !debug_enabled() {
        r.remove(cv_model::modules::demo::ID);
    }
    r
}

fn open_native(wb: &mut Workbench, root: PathBuf) {
    open_workspace(wb, root, &WorkspaceEnv::native());
}

/// Load the corpus' page/output snapshot, then replay its watch session.
pub fn open_corpus(wb: &mut Workbench, corpus: &str) -> StubEngine {
    open_corpus_tapped(wb, corpus, |_| {})
}

fn open_corpus_tapped(
    wb: &mut Workbench,
    corpus: &str,
    tap: impl FnMut(&Envelope) + Send + 'static,
) -> StubEngine {
    // Fixture evidence never lands in a real workspace's journal.
    wb.set_store(Box::new(EphemeralStore::new()));
    wb.load_snapshot(&snapshot::corpus_snapshot(corpus));
    let engine = StubEngine::new(corpus);
    cv_model::modules::engine::install(Box::new(verbs::FixtureVerbs::new(
        engine.clone(),
        wb.inbox(),
    )));
    cv_model::modules::doctor::installed().update(|f| f.engine = doctor::fixture(corpus, &engine));
    attach_engine_tapped(wb, &engine, tap);
    engine
}

/// Broken corpora's watch sessions fail before emitting diagnostics; the
/// one-shot build's stderr carries them (as `ProcessEngine` does).
pub fn open_broken(wb: &mut Workbench, corpus: &str) {
    open_broken_inner(wb, corpus, false);
}

/// The same broken capture with the fatal watch retired before the
/// diagnostic one-shot, matching native recovery's event order.
pub fn open_broken_recovered(wb: &mut Workbench, corpus: &str) {
    open_broken_inner(wb, corpus, true);
}

fn open_broken_inner(wb: &mut Workbench, corpus: &str, stop_watch: bool) {
    use cv_core::events::AppEvent;
    use cv_core::events::engine::EngineEvent;
    use std::sync::{Arc, Mutex};

    let fatal = Arc::new(Mutex::new(None::<EventId>));
    let seen_fatal = fatal.clone();
    let engine = open_corpus_tapped(wb, corpus, move |e| {
        if matches!(
            &e.payload,
            AppEvent::Engine(EngineEvent::BuildFailed {
                diagnostics,
                recoverable: false,
                ..
            }) if diagnostics.is_empty()
        ) {
            *seen_fatal.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.event_id.clone());
        }
    });
    // Recover stderr diagnostics only when the watch session failed
    // without any: the one-shot build must not replace located ones.
    if !has_watch_diagnostics(wb) {
        if stop_watch {
            wb.stop_watch();
            wb.drain();
            let cause = fatal.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let _ = engine.run_caused(&Verb::Build, wb.sink(), cause.as_ref());
        } else {
            let _ = engine.run(&Verb::Build, wb.sink());
        }
        wb.drain();
    }
}

fn has_watch_diagnostics(wb: &Workbench) -> bool {
    wb.registry
        .index_of("activity")
        .and_then(|i| wb.registry.get(i))
        .is_some_and(|m| m.list_len(Some("diagnostics")) > 0)
}

fn show(wb: &mut Workbench, module: &str) {
    let i = wb.registry.index_of(module).expect("module registered");
    wb.activate(i);
}

/// A live session mid-watch: every captured envelope but the last, so
/// the session is open and the rebuild has not landed yet.
pub fn mid_watch(wb: &mut Workbench, corpus: &str) {
    wb.set_store(Box::new(EphemeralStore::new()));
    wb.load_snapshot(&snapshot::corpus_snapshot(corpus));
    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Envelope>::new()));
    let c = captured.clone();
    let _h = StubEngine::new(corpus).replay_watch(Box::new(move |e| c.lock().unwrap().push(e)));
    let envs = std::mem::take(&mut *captured.lock().unwrap());
    let mut sink = wb.sink();
    for e in envs.into_iter().rev().skip(1).rev() {
        sink(e);
    }
    wb.drain();
}

fn demo(wb: &mut Workbench) {
    boot(wb);
    show(wb, "demo");
}

fn canary(wb: &mut Workbench) {
    demo(wb);
    wb.select_row(1);
}

/// Signature effects on (issue #57): the canary with the opt-in flag set,
/// a live watch session and finished builds. Draws rune-fx layers only in
/// a build with the `effects` feature.
fn effects(wb: &mut Workbench) {
    wb.set_effects(true);
    canary(wb);
}

fn pages_5k(wb: &mut Workbench) {
    demo(wb);
    wb.set_nav("pages");
    wb.select_row(2);
}

fn palette(wb: &mut Workbench) {
    demo(wb);
    wb.palette.toggle();
    "degrade".chars().for_each(|c| wb.palette.type_char(c));
}

fn light(wb: &mut Workbench) {
    canary(wb);
    wb.set_mode(Mode::Light);
    wb.set_reduced_motion(true);
}

fn degraded(cmd: &str, wb: &mut Workbench) {
    demo(wb);
    wb.run_command(cmd);
}

fn pages(wb: &mut Workbench) {
    boot(wb);
    show(wb, "pages");
    wb.select_key("guides/publishing.md");
}

fn graph(wb: &mut Workbench) {
    boot(wb);
    show(wb, "pages");
    wb.select_key("guides/publishing.md");
    show(wb, "graph");
    wb.set_nav("neighborhood");
    wb.select_key("guides/publishing");
}

fn graph_no_graph(wb: &mut Workbench) {
    wb.load_snapshot(&snapshot::corpus_snapshot("broken-frontmatter"));
    show(wb, "graph");
    wb.select_key("graph-projection-state");
}

fn graph_stale(wb: &mut Workbench) {
    let mut snap = snapshot::corpus_snapshot(CANARY_CORPUS);
    snap.pages.push(PageRecord {
        path: "guides/added-after-ir.md".into(),
        id: "guides/added-after-ir".into(),
        title: "Added after the IR build".into(),
        ..Default::default()
    });
    snap.graph_projection.uncovered_pages = 1;
    wb.load_snapshot(&snap);
    show(wb, "graph");
    wb.select_key("guides/publishing");
}

fn graph_malformed(wb: &mut Workbench) {
    let mut snap = snapshot::corpus_snapshot("broken-frontmatter");
    snap.ir_graph = None;
    snap.graph_projection = GraphProjection {
        availability: GraphProjectionAvailability::Malformed,
        source: Some(".cv/ir/graph.json".into()),
        detail: Some(
            ".cv/ir/graph.json: invalid JSON: EOF while parsing an object at line 1 column 8"
                .into(),
        ),
        ..GraphProjection::default()
    };
    wb.load_snapshot(&snap);
    show(wb, "graph");
    wb.select_key("graph-projection-state");
}

fn graph_projection_fallback(wb: &mut Workbench) {
    let mut snap = snapshot::corpus_snapshot(CANARY_CORPUS);
    snap.graph_projection.source = Some(".boris/graph.json".into());
    snap.graph_projection.detail = Some(
        "newest projection .cv/ir/graph.json is malformed (invalid JSON: EOF while parsing an object); using older valid projection .boris/graph.json".into(),
    );
    wb.load_snapshot(&snap);
    show(wb, "graph");
    wb.select_key("guides/publishing");
}

fn graph_empty_relations(wb: &mut Workbench) {
    wb.load_snapshot(&snapshot::corpus_snapshot("dogfood"));
    show(wb, "graph");
    wb.select_key("agents");
}

fn graph_empty_relations_current(wb: &mut Workbench) {
    let mut snap = snapshot::corpus_snapshot(CANARY_CORPUS);
    let mut graph = snap
        .ir_graph
        .as_ref()
        .expect("happy IR capture is loaded")
        .as_ref()
        .clone();
    assert_ne!(graph.schema_version, cv_contracts::graph::SCHEMA_V02);
    assert!(!graph.relations.is_empty());
    graph.relations.clear();
    snap.ir_graph = Some(std::sync::Arc::new(graph));
    wb.load_snapshot(&snap);
    show(wb, "graph");
    wb.select_key("guides/publishing");
}

fn graph_engine_absent(wb: &mut Workbench) {
    mid_watch(wb, "happy");
    wb.disclose(DegradedReason::EngineAbsent);
    show(wb, "graph");
    wb.select_key("guides/publishing");
}

fn outputs(wb: &mut Workbench) {
    boot(wb);
    show(wb, "outputs");
    wb.select_key("index.html");
}

fn activity(wb: &mut Workbench) {
    boot(wb);
    show(wb, "activity");
    wb.select_row(0);
}

fn broken(corpus: &str, wb: &mut Workbench) {
    open_broken(wb, corpus);
    show(wb, "pages");
    wb.set_nav("issues");
    wb.select_row(0);
}

fn activity_broken(wb: &mut Workbench) {
    open_broken(wb, "broken-parent");
    show(wb, "activity");
    wb.set_nav("file:orphan.md");
    wb.select_row(0);
}

/// A folder with only `content/`: Boris's first watch build fails
/// non-recoverably (`ELAYOUT`, no theme) and the banner names that cause.
fn content_only(wb: &mut Workbench) {
    open_broken(wb, "content-only");
    show(wb, "pages");
}

fn empty(wb: &mut Workbench) {
    wb.load_snapshot(&ProjectSnapshot {
        epoch: 1,
        ..Default::default()
    });
    show(wb, "pages");
}

fn mid(wb: &mut Workbench) {
    mid_watch(wb, "happy");
    show(wb, "activity");
    wb.select_row(0);
}

fn pages_degraded(reason: DegradedReason, wb: &mut Workbench) {
    mid_watch(wb, "happy");
    wb.disclose(reason);
    show(wb, "pages");
    wb.select_key("index.md");
}

/// Engine absent on a real machine: the boot status names how many
/// places were searched, and the toast stays compact and closable.
fn engine_absent_toast(wb: &mut Workbench) {
    pages_degraded(DegradedReason::EngineAbsent, wb);
    let searched = (0..24)
        .map(|i| PathBuf::from(format!("/opt/tool-{i}/bin/boris")))
        .collect();
    let e = cv_engine::error::EngineError::NotFound { searched };
    wb.evidence_status(format!("/workspace/happy: {e}"));
}

fn audit(wb: &mut Workbench) {
    boot(wb);
    show(wb, "audit");
}

fn audit_empty(wb: &mut Workbench) {
    wb.load_snapshot(&ProjectSnapshot {
        epoch: 1,
        ..Default::default()
    });
    show(wb, "audit");
}

fn audit_detail(wb: &mut Workbench) {
    audit(wb);
    wb.select_row(0);
}

/// The build finished but its rendered pages are unreadable: their rules
/// disclose "not checked" instead of passing silently.
fn audit_degraded(wb: &mut Workbench) {
    let mut snap = snapshot::corpus_snapshot(CANARY_CORPUS);
    snap.artifact_root = None;
    wb.load_snapshot(&snap);
    attach_engine(wb, &StubEngine::new(CANARY_CORPUS));
    show(wb, "audit");
    wb.set_nav("limited");
    wb.select_row(0);
}

fn reset_audit_with_filters(
    wb: &mut Workbench,
    filters: Vec<cv_core::store::SmartFilter>,
    warning: Option<String>,
) {
    cv_model::modules::audit::install(Box::new(audit::DiskPort::ephemeral_with_filters(
        filters, warning,
    )));
    wb.reset_project(workspace_registry());
}

fn compiler_filter() -> cv_core::store::SmartFilter {
    cv_core::store::SmartFilter {
        id: cv_core::id::StableId("filter-1".into()),
        name: "Compiler".into(),
        predicate: cv_core::store::Predicate {
            conj: vec![cv_core::store::Term {
                field: "pack".into(),
                op: cv_core::store::Op::Eq,
                value: cv_core::id::AttrValue::Text(cv_model::modules::audit::COMPILER_PACK.into()),
            }],
        },
    }
}

fn scene_diag(build: u64) -> cv_core::diagnostic::Diagnostic {
    cv_core::diagnostic::Diagnostic {
        code: "EFRONTMATTER".into(),
        severity: cv_core::diagnostic::Severity::Error,
        span: Some(cv_core::diagnostic::Span {
            path: "index.md".into(),
            start: 0,
            end: 1,
            line: 3,
            col: 1,
        }),
        message: "frontmatter is invalid".into(),
        build_version: Some(cv_core::events::BuildId(format!("scene-b{build}"))),
    }
}

fn inject_failed(wb: &mut Workbench, seq: u64, diagnostics: Vec<cv_core::diagnostic::Diagnostic>) {
    use cv_core::events::engine::{BuildPhase, EngineEvent};
    use cv_core::events::{AppEvent, BuildId, Cursor, EventId, SessionId, SnapshotEpoch};
    use cv_core::id::WorkspaceId;
    let env = Envelope {
        cause: None,
        workspace: WorkspaceId("scene".into()),
        snapshot_epoch: SnapshotEpoch(1),
        build_id: Some(BuildId(format!("scene-b{seq}"))),
        cursor: Cursor {
            session: SessionId("scene".into()),
            seq,
        },
        event_id: EventId(format!("scene-e{seq}")),
        payload: AppEvent::Engine(EngineEvent::BuildFailed {
            phase: BuildPhase::Rebuild,
            diagnostics,
            recoverable: true,
        }),
    };
    let mut sink = wb.sink();
    sink(env);
    wb.drain();
}

fn audit_stale(wb: &mut Workbench) {
    reset_audit_with_filters(wb, Vec::new(), None);
    boot(wb);
    inject_failed(wb, 2, Vec::new());
    show(wb, "audit");
    wb.select_row(0);
}

fn audit_diagnostics(wb: &mut Workbench) {
    reset_audit_with_filters(wb, Vec::new(), None);
    open_broken(wb, "broken-frontmatter");
    show(wb, "audit");
    wb.select_row(0);
}

fn audit_mixed(wb: &mut Workbench) {
    reset_audit_with_filters(wb, Vec::new(), None);
    boot(wb);
    inject_failed(wb, 2, vec![scene_diag(2)]);
    show(wb, "audit");
    wb.select_row(0);
}

fn audit_corrupted_filters(wb: &mut Workbench) {
    reset_audit_with_filters(
        wb,
        vec![compiler_filter()],
        Some("corruption recovered: 1 undecodable line(s) skipped".into()),
    );
    boot(wb);
    inject_failed(wb, 2, vec![scene_diag(2)]);
    show(wb, "audit");
    wb.select_row(0);
}

/// Named scenes: `cv-app --scene <name> --tree t.json --snap s.png`.
pub const SCENES: &[Scene] = &[
    ("canary", canary),
    ("pages-5k", pages_5k),
    ("palette", palette),
    ("light", light),
    ("engine-absent", |wb| {
        degraded("demo.degrade.engine-absent", wb)
    }),
    ("version-mismatch", |wb| {
        degraded("demo.degrade.version-mismatch", wb)
    }),
    ("watch-dead", |wb| degraded("demo.degrade.watch-dead", wb)),
    ("store-corrupt", |wb| {
        degraded("demo.degrade.store-corrupt", wb)
    }),
    ("pages", pages),
    ("graph", graph),
    ("graph-no-graph", graph_no_graph),
    ("graph-stale", graph_stale),
    ("graph-malformed", graph_malformed),
    ("graph-projection-fallback", graph_projection_fallback),
    ("graph-empty-relations", graph_empty_relations),
    (
        "graph-empty-relations-current",
        graph_empty_relations_current,
    ),
    ("graph-engine-absent", graph_engine_absent),
    ("outputs", outputs),
    ("activity", activity),
    ("broken-duplicate-id", |wb| {
        broken("broken-duplicate-id", wb)
    }),
    ("broken-frontmatter", |wb| broken("broken-frontmatter", wb)),
    ("broken-parent", |wb| broken("broken-parent", wb)),
    ("broken-textile", |wb| broken("broken-textile", wb)),
    ("broken-wikilink", |wb| broken("broken-wikilink", wb)),
    ("dogfood", |wb| broken("dogfood", wb)),
    ("activity-broken", activity_broken),
    ("empty", empty),
    ("mid-watch", mid),
    ("pages-engine-absent", |wb| {
        pages_degraded(DegradedReason::EngineAbsent, wb)
    }),
    ("engine-absent-toast", engine_absent_toast),
    ("pages-version-mismatch", |wb| {
        pages_degraded(
            DegradedReason::EngineVersionMismatch {
                found: "0.8.2".into(),
                want: "2026.12.0".into(),
            },
            wb,
        )
    }),
    ("pages-watch-dead", |wb| {
        pages_degraded(DegradedReason::WatchDead, wb)
    }),
    ("pages-store-corrupt", |wb| {
        pages_degraded(DegradedReason::StoreCorrupt, wb)
    }),
    ("research-empty", research::empty),
    ("research-promote", research::promote),
    ("research-degraded", research::degraded),
    ("research-missing-oliver", research::missing_oliver),
    ("research-textile", research::textile),
    ("research-cooklang", research::cooklang),
    ("research-search-no-results", research::search_no_results),
    ("research-restart", research::restart),
    ("audit-empty", audit_empty),
    ("audit", audit),
    ("audit-detail", audit_detail),
    ("audit-degraded", audit_degraded),
    ("publish", publish::scene::runs),
    ("publish-detail", publish::scene::detail),
    ("publish-unknown", publish::scene::unknown),
    ("publish-empty", publish::scene::empty),
    ("publish-degraded", publish::scene::degraded),
    ("dialog-confirm", dialogs::confirm),
    ("dialog-prompt", dialogs::prompt),
    ("dialog-form", dialogs::form),
    ("dialog-choose", dialogs::choose),
    ("dialog-secret", dialogs::secret),
    ("dialog-progress", dialogs::progress),
    ("effects", effects),
    ("content-only", content_only),
    ("doctor", doctor::scene::healthy),
    ("doctor-engine-absent", doctor::scene::engine_absent),
    ("doctor-version-mismatch", doctor::scene::version_mismatch),
    ("doctor-lab-absent", doctor::scene::lab_absent),
    ("doctor-lab-mismatch", doctor::scene::lab_mismatch),
    ("doctor-imports-missing", doctor::scene::imports_missing),
    ("doctor-imports-degraded", doctor::scene::imports_degraded),
    ("doctor-watch-dead", doctor::scene::watch_dead),
    ("publish-approve", publish::scene::approve),
    ("publish-delivered", publish::scene::delivered),
    ("publish-refused", publish::scene::refused),
    ("publish-reconciled", publish::scene::reconciled),
    ("migrate-empty", migrate::scene::empty),
    ("migrate", migrate::scene::runs),
    ("migrate-review", migrate::scene::review),
    ("migrate-lab-absent", migrate::scene::lab_absent),
    ("migrate-undecodable", migrate::scene::undecodable),
    ("verb-build", verbs::scene::build),
    ("verb-content-failure", verbs::scene::content_failure),
    ("verb-usage-error", verbs::scene::usage_error),
    ("verb-impact", verbs::scene::impact),
    ("verb-check-audit", verbs::scene::check),
    ("audit-content-empty", content_audit::scene::empty),
    ("audit-content-no-policy", content_audit::scene::no_policy),
    ("audit-content-report", content_audit::scene::report_summary),
    ("audit-content-findings", content_audit::scene::findings),
    (
        "audit-content-zero-population",
        content_audit::scene::zero_population,
    ),
    ("audit-content-running", content_audit::scene::running),
    (
        "audit-content-malformed-policy",
        content_audit::scene::malformed_policy,
    ),
    (
        "audit-content-root-input",
        content_audit::scene::root_input_refused,
    ),
    (
        "audit-content-absent-binary",
        content_audit::scene::absent_binary,
    ),
    (
        "audit-content-version-mismatch",
        content_audit::scene::version_mismatch,
    ),
    (
        "audit-content-stale-report",
        content_audit::scene::stale_report,
    ),
    ("audit-stale", audit_stale),
    ("audit-diagnostics", audit_diagnostics),
    ("audit-mixed", audit_mixed),
    ("audit-corrupted-filters", audit_corrupted_filters),
];

fn import_native(wb: &mut cv_model::workbench::Workbench, job: cv_model::command::ImportJob) {
    let _ = migrate::spawn_import(wb, job);
}

fn content_audit_native(
    wb: &mut cv_model::workbench::Workbench,
    job: cv_model::command::ContentAuditJob,
) {
    let _ = content_audit::spawn_content_audit(wb, job);
}

pub fn launch() -> Launch {
    Launch {
        title: "Capture Vector",
        init,
        boot: native_boot,
        open: open_native,
        create: new_workspace::create_native,
        adopt: migrate::adopt::adopt_native,
        edit: editor::edit_page,
        edit_workspace: editor::edit_workspace_file,
        import: import_native,
        content_audit: content_audit_native,
        scenes: SCENES,
    }
}

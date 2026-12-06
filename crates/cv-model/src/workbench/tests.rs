use super::*;
use crate::modules::audit::{
    self, ContentAuditCompleteRun, ContentAuditEvidence, LinkAuditEvidence,
};
use crate::modules::migrate::{self, ImportRun, Imports, MemoryPort, RunStatus};
use cv_contracts::content_audit::ReportV2;
use cv_core::events::SessionId;

#[test]
fn palette_enablement_tracks_row_selection_before_any_command_runs() {
    let mut run = ImportRun::new("20261127-hugo", RunStatus::Ok);
    run.mode = "hugo".into();
    run.source = "mini-hugo".into();
    migrate::install(Box::new(MemoryPort {
        imports: Imports {
            runs: vec![run],
            ..Imports::default()
        },
        records: Vec::new(),
    }));
    let mut wb = Workbench::new(Registry::with_all());
    let migrate_index = wb.registry.index_of(migrate::ID).unwrap();
    wb.activate(migrate_index);
    wb.select_row(0);

    let adopt = wb
        .commands()
        .into_iter()
        .find(|c| c.id == migrate::ADOPT)
        .unwrap();
    assert_eq!(
        adopt.disabled, None,
        "the palette must use the row selection visible in the list"
    );
}

#[test]
fn blank_query_ranks_actionable_active_module_commands_before_maintenance_and_disabled_rows() {
    use crate::modules::publish;

    let mut wb = Workbench::new(Registry::with_all());
    let publish_index = wb.registry.index_of(publish::ID).unwrap();
    wb.activate(publish_index);
    let cmds = wb.commands();
    let ids: Vec<&str> = wb
        .palette
        .matches(&cmds)
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    let first_publish = ids
        .iter()
        .position(|id| id.starts_with("publish."))
        .unwrap();
    let first_audit = ids.iter().position(|id| id.starts_with("audit.")).unwrap();
    assert!(
        first_publish < first_audit,
        "active Publish commands must lead the blank inventory: {ids:?}"
    );
    let cancel = ids
        .iter()
        .position(|id| *id == "audit.content.cancel")
        .unwrap();
    assert!(
        first_publish < cancel,
        "lifecycle commands must not trail cancellation inventory: {ids:?}"
    );
}

#[test]
fn a_broad_module_name_query_prefers_navigation_over_copying_evidence() {
    let mut wb = Workbench::new(Registry::with_all());
    for c in "doctor".chars() {
        wb.palette.type_char(c);
    }
    let cmds = wb.commands();
    let hits = wb.palette.matches(&cmds);
    assert_eq!(
        hits[0].id,
        "shell.doctor",
        "Open Doctor leads: {:?}",
        hits.iter().map(|c| c.id.as_str()).collect::<Vec<_>>()
    );
    assert!(
        hits.iter().any(|c| c.id == "doctor.copy-bundle"),
        "the utility remains available for an explicit choice"
    );
}

#[test]
fn a_disabled_engine_verb_names_doctor_as_its_next_action() {
    let mut wb = Workbench::new(Registry::with_all());
    let cmd = wb
        .commands()
        .into_iter()
        .find(|c| c.id == "engine.build")
        .unwrap();
    assert!(cmd.disabled.is_some());
    let action = cmd.disabled_action.clone().expect("next action");
    assert_eq!(action.label, "Open Doctor");
    assert_eq!(action.command, "shell.doctor");

    wb.activate_palette_command(&cmd);
    assert_eq!(wb.registry.get(wb.active).unwrap().spec().id, "doctor");
}

#[test]
fn shell_effects_invalidate_list_rows_centrally() {
    let mut wb = Workbench::new(Registry::with_all());
    let before = wb.list_revision();
    assert!(wb.inbox().send(Inbound::Effect(Box::new(FnEffect::new(
        |_: &mut Workbench| {},
    )))));
    assert!(wb.drain());
    assert_ne!(wb.list_revision(), before);
}

#[test]
fn link_audit_notices_reclamp_selection_and_clear_rows_that_leave_open() {
    audit::install(Box::new(audit::MemoryPort::default()));
    let mut wb = Workbench::new(Registry::with_all());
    wb.session.workspace = Some(PathBuf::from("/ws"));
    let audit_index = wb.registry.index_of(audit::ID).unwrap();
    wb.activate(audit_index);
    assert_eq!(wb.active_nav(), Some("open"));

    let evidence = |source: &str| LinkAuditEvidence {
        source: source.into(),
        target: "/missing".into(),
        line: 3,
        kind: "missing_route".into(),
        reason: "local href did not resolve to a generated file".into(),
    };
    let notice = |run_id: &str, sources: &[&str]| ShellNotice::LinkAuditEvidence {
        workspace: PathBuf::from("/ws"),
        run_id: run_id.into(),
        findings: sources.iter().map(|source| evidence(source)).collect(),
    };

    wb.notice(notice("run-1", &["m.html", "n.html", "p.html"]));
    assert_eq!(wb.list_len(), 3);
    let selected = wb.row(0).key;
    wb.select_row(0);

    wb.notice(notice("run-2", &["a.html", "m.html", "n.html", "p.html"]));
    assert_eq!(
        wb.windows.primary.row,
        Some((1, selected.clone())),
        "the notice reconciles the selected key with its post-insertion index"
    );
    let want = wb.row(2).key;
    wb.move_row(1);
    assert_eq!(wb.selected_key(), Some(want.as_str()));

    wb.select_key(&selected);
    wb.notice(notice("run-3", &[]));
    assert_eq!(wb.list_len(), 0);
    assert_eq!(wb.selected_key(), None);
    assert_eq!(wb.windows.primary.row, None);
}

fn content_audit_report(rel: &str) -> ReportV2 {
    let path = cv_fixtures::fixtures_root()
        .join("captures/content-audit")
        .join(rel)
        .join("out/report.v2.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    ReportV2::decode(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn content_audit_notice(workspace: &str, rel: &str, run_id: &str) -> ShellNotice {
    ShellNotice::ContentAuditEvidence {
        workspace: PathBuf::from(workspace),
        evidence: ContentAuditEvidence::complete(ContentAuditCompleteRun::new(
            run_id,
            content_audit_report(rel),
        )),
    }
}

#[test]
fn content_audit_notices_route_to_the_current_workspace_and_reclamp_selection() {
    audit::install(Box::new(audit::MemoryPort::default()));
    let mut wb = Workbench::new(Registry::with_all());
    wb.session.workspace = Some(PathBuf::from("/ws"));
    let audit_index = wb.registry.index_of(audit::ID).unwrap();
    wb.activate(audit_index);

    wb.notice(content_audit_notice(
        "/other",
        "policy-findings",
        "foreign-run",
    ));
    assert_eq!(wb.list_len(), 0, "foreign evidence must not merge");

    wb.notice(content_audit_notice("/ws", "policy-findings", "run-1"));
    assert_eq!(wb.list_len(), 5);
    wb.select_row(0);
    assert!(wb.selected_key().is_some());

    wb.notice(content_audit_notice("/ws", "duplicate-id", "run-2"));
    assert_eq!(wb.list_len(), 3);
    assert_eq!(wb.selected_key(), None);
    assert_eq!(wb.windows.primary.row, None);
}

#[test]
fn bookkeeping_never_overwrites_an_operation_outcome() {
    migrate::install(Box::new(MemoryPort {
        imports: Imports::default(),
        records: Vec::new(),
    }));
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("adopted 2 pages and 1 asset from run-1 into content/imported/site");

    wb.run_command(migrate::REFRESH);

    assert_eq!(
        wb.chrome.status,
        "adopted 2 pages and 1 asset from run-1 into content/imported/site"
    );
    assert_eq!(wb.status_kind(), Some(crate::status::StatusKind::Outcome));
}

#[test]
fn progress_for_a_new_operation_replaces_an_old_outcome_and_holds_against_ambient_notices() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("Import finished; the run is in Runs");

    assert!(wb.progress_status("Building the site…"));
    assert_eq!(wb.chrome.status, "Building the site…");
    assert_eq!(wb.status_kind(), Some(crate::status::StatusKind::Progress));

    assert!(!wb.bookkeeping_status("3 import run(s) loaded"));
    assert!(!wb.evidence_status("boris build finished (exit 0, 12 ms)"));
    assert_eq!(wb.chrome.status, "Building the site…");

    assert!(wb.outcome_status("Site build finished"));
    assert_eq!(wb.chrome.status, "Site build finished");
    assert_eq!(wb.status_kind(), Some(crate::status::StatusKind::Outcome));
}

#[test]
fn engine_evidence_for_a_new_operation_can_replace_an_old_outcome() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("Import finished; the run is in Runs");

    let operation = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_evidence(
        operation,
        "Boris watch stopped · running one build for diagnostics…"
    )));
    assert_eq!(
        wb.chrome.status,
        "Boris watch stopped · running one build for diagnostics…"
    );
    assert_eq!(
        wb.status_kind(),
        Some(crate::status::StatusKind::EngineEvidence)
    );
}

#[test]
fn terminal_operation_evidence_completes_opening_progress_while_ambient_evidence_stays_out() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("Import finished; the run is in Runs");
    let operation = wb.begin_status_operation();

    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        operation,
        "Opening workspace /site…"
    )));
    assert!(!wb.evidence_status("boris build finished (exit 0, 12 ms)"));
    assert_eq!(wb.chrome.status, "Opening workspace /site…");

    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            operation,
            "/site · boris/2026.12.0 (Path) · watch"
        ))
    );
    assert_eq!(wb.chrome.status, "/site · boris/2026.12.0 (Path) · watch");
    assert_eq!(
        wb.status_kind(),
        Some(crate::status::StatusKind::EngineEvidence)
    );

    assert!(
        !wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            operation,
            "stale boot evidence"
        ))
    );
    assert!(wb.evidence_status("Boris one-shot build succeeded · reopen workspace"));
    assert_eq!(
        wb.chrome.status, "Boris one-shot build succeeded · reopen workspace",
        "terminal evidence must close the opening operation so later engine truth can land"
    );
}

#[test]
fn intermediate_operation_evidence_does_not_close_the_operation_boundary() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("Import finished; the run is in Runs");
    let operation = wb.begin_status_operation();

    assert!(wb.set_status_notice(StatusNotice::operation_evidence(
        operation,
        "research notes not persisted: locked"
    )));
    assert_eq!(wb.chrome.status, "research notes not persisted: locked");

    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            operation,
            "research notes not persisted: locked · /site: boris not found"
        ))
    );
    assert_eq!(
        wb.chrome.status,
        "research notes not persisted: locked · /site: boris not found"
    );
}

#[test]
fn ambient_engine_evidence_does_not_overwrite_a_fresh_outcome() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("Import finished; the run is in Runs");

    assert!(!wb.evidence_status("boris build finished (exit 0, 12 ms)"));
    assert_eq!(wb.chrome.status, "Import finished; the run is in Runs");
}

#[test]
fn ambient_notices_replace_one_another_when_no_foreground_status_is_live() {
    let mut wb = Workbench::new(Registry::with_all());

    assert!(wb.bookkeeping_status("3 import run(s) loaded"));
    assert!(wb.evidence_status("boris build finished (exit 0, 12 ms)"));
    assert_eq!(wb.chrome.status, "boris build finished (exit 0, 12 ms)");
    assert!(wb.bookkeeping_status("4 import run(s) loaded"));
    assert_eq!(wb.chrome.status, "4 import run(s) loaded");
}

#[test]
fn watch_restart_is_offered_only_while_the_watch_is_dead() {
    let mut wb = Workbench::new(Registry::with_all());
    assert!(wb.commands().iter().all(|c| c.id != "watch.restart"));
    wb.disclose(DegradedReason::WatchDead);
    assert!(wb.commands().iter().any(|c| c.id == "watch.restart"));
    wb.apply(Intent::Recover);
    assert!(wb.commands().iter().all(|c| c.id != "watch.restart"));
}

#[test]
fn watch_restart_reopens_the_workspace() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.session.workspace = Some(PathBuf::from("/ws"));
    wb.run_command("watch.restart");
    assert_eq!(
        wb.requests,
        vec![ShellRequest::OpenWorkspace(PathBuf::from("/ws"))]
    );
}

#[test]
fn watch_restart_without_a_workspace_only_notes_the_status() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.run_command("watch.restart");
    assert!(wb.requests.is_empty());
    assert_eq!(wb.chrome.status, "no workspace open");
}

struct DropWatch {
    session: SessionId,
    dropped: Arc<std::sync::atomic::AtomicBool>,
}

impl WatchHandle for DropWatch {
    fn session(&self) -> &SessionId {
        &self.session
    }
    fn stop(&mut self) {}
}

impl Drop for DropWatch {
    fn drop(&mut self) {
        self.dropped
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn failed_try_send_returns_the_watch_message_instead_of_dropping_it() {
    let mut wb = Workbench::new(Registry::with_all());
    let inbox = wb.inbox();
    wb.reset_project(Registry::default());
    let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let message = inbox
        .try_send(Inbound::Watch(Box::new(DropWatch {
            session: SessionId("dead-generation".into()),
            dropped: dropped.clone(),
        })))
        .expect_err("the reset generation refuses the send");
    assert!(
        !dropped.load(std::sync::atomic::Ordering::SeqCst),
        "try_send must not drop the cleanup-owning message inside the caller's critical section"
    );
    drop(message);
    assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn terminal_boot_evidence_cannot_close_an_unrelated_newer_operation() {
    let mut wb = Workbench::new(Registry::with_all());
    let boot = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        boot,
        "Opening workspace /site…"
    )));
    let newer = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        newer,
        "Site build running…"
    )));

    assert!(
        !wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            boot,
            "stale boot evidence"
        ))
    );
    assert_eq!(wb.chrome.status, "Site build running…");

    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            newer,
            "build evidence terminal"
        ))
    );
    assert_eq!(wb.chrome.status, "build evidence terminal");
}

#[test]
fn foreign_completion_cannot_close_opening_operation() {
    let mut wb = Workbench::new(Registry::with_all());
    let opening = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        opening,
        "Opening workspace /site…"
    )));

    // Immediate foreign/uncorrelated completion text may be shown as a fact,
    // but it has no causal right to consume opening's token.
    assert!(wb.outcome_status("inventory finished for a workspace that is no longer open"));
    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            opening,
            "/site · boris/2026.12.0 (Path) · watch"
        ))
    );
    assert_eq!(wb.chrome.status, "/site · boris/2026.12.0 (Path) · watch");
}

#[test]
fn ambient_bookkeeping_cannot_overwrite_a_live_operation_evidence_notice() {
    let mut wb = Workbench::new(Registry::with_all());
    let opening = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_evidence(
        opening,
        "finding snoozes not persisted: sqlite is read-only"
    )));
    assert!(!wb.bookkeeping_status("workspace presentation reloaded"));
    assert_eq!(
        wb.chrome.status,
        "finding snoozes not persisted: sqlite is read-only"
    );
}

#[test]
fn reopening_retires_the_prior_workspace_generation_operation() {
    let mut wb = Workbench::new(Registry::with_all());
    let first = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        first,
        "Opening workspace /site…"
    )));
    wb.reset_project(Registry::with_all());
    let second = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        second,
        "Opening workspace /site again…"
    )));

    assert!(
        !wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            first,
            "first boot evidence"
        ))
    );
    assert_eq!(wb.chrome.status, "Opening workspace /site again…");
    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            second,
            "second boot evidence"
        ))
    );
    assert_eq!(wb.chrome.status, "second boot evidence");
}

#[test]
fn an_operation_outcome_does_not_close_an_unrelated_live_operation() {
    let mut wb = Workbench::new(Registry::with_all());
    let build = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        build,
        "Site build running…"
    )));
    let creation = wb.begin_shell_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_outcome(
        creation,
        "Workspace created; opening it now."
    )));
    assert_eq!(wb.chrome.status, "Workspace created; opening it now.");

    // Creation closed only itself. The still-live build can return to the
    // foreground with its own causal progress rather than being consumed.
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        build,
        "Site build finishing…"
    )));
    assert_eq!(wb.chrome.status, "Site build finishing…");
    assert!(!wb.bookkeeping_status("workspace presentation reloaded"));
}

#[test]
fn dismissing_the_toast_does_not_close_the_live_operation() {
    let mut wb = Workbench::new(Registry::with_all());
    let opening = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        opening,
        "Opening workspace /site…"
    )));
    assert!(wb.clear_status());
    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            opening,
            "/site · boris/2026.12.0 (Path) · watch"
        ))
    );
    assert_eq!(wb.chrome.status, "/site · boris/2026.12.0 (Path) · watch");
}

#[test]
fn a_transient_status_dismisses_itself_after_its_lifetime() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("Site build failed · see Activity");

    let (changed, wake) = wb.tick_status(0.0);
    assert!(!changed);
    assert_eq!(wake, Some(crate::status::STATUS_TOAST_SECS));

    let (changed, wake) = wb.tick_status(crate::status::STATUS_TOAST_SECS - 0.5);
    assert!(!changed);
    assert_eq!(wake, Some(0.5));
    assert_eq!(wb.chrome.status, "Site build failed · see Activity");

    let (changed, wake) = wb.tick_status(crate::status::STATUS_TOAST_SECS + 0.5);
    assert!(changed);
    assert_eq!(wake, None);
    assert!(wb.chrome.status.is_empty());
    assert_eq!(wb.status_kind(), None);
}

#[test]
fn ambient_and_completed_statuses_all_expire() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.bookkeeping_status("3 import run(s) loaded");
    wb.tick_status(0.0);
    assert!(wb.tick_status(crate::status::STATUS_TOAST_SECS + 0.5).0);
    assert!(wb.chrome.status.is_empty());

    wb.evidence_status("/site · boris/2026.12.0 (Path) · watch");
    wb.tick_status(0.0);
    assert!(wb.tick_status(crate::status::STATUS_TOAST_SECS + 0.5).0);
    assert!(wb.chrome.status.is_empty());

    // A terminal notice that just closed its operation is still a
    // notification: the operation being over makes it transient.
    let operation = wb.begin_status_operation();
    assert!(
        wb.set_status_notice(StatusNotice::terminal_operation_evidence(
            operation,
            "second boot evidence"
        ))
    );
    wb.tick_status(0.0);
    assert!(wb.tick_status(crate::status::STATUS_TOAST_SECS + 0.5).0);
    assert!(wb.chrome.status.is_empty());
}

#[test]
fn a_live_operation_status_does_not_expire() {
    let mut wb = Workbench::new(Registry::with_all());
    let opening = wb.begin_status_operation();
    assert!(wb.set_status_notice(StatusNotice::operation_progress(
        opening,
        "Opening workspace /site…"
    )));

    assert_eq!(
        wb.tick_status(crate::status::STATUS_TOAST_SECS * 3.0),
        (false, None)
    );
    assert_eq!(wb.chrome.status, "Opening workspace /site…");

    // Once the operation's terminal notice lands, the clock starts.
    assert!(wb.set_status_notice(StatusNotice::operation_outcome(opening, "/site · 4 pages")));
    wb.tick_status(crate::status::STATUS_TOAST_SECS * 3.0);
    assert!(
        wb.tick_status(crate::status::STATUS_TOAST_SECS * 4.0).0,
        "the terminal outcome expires like any notification"
    );
    assert!(wb.chrome.status.is_empty());
}

#[test]
fn a_new_status_restarts_the_toast_lifetime() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("first");
    wb.tick_status(0.0);
    wb.outcome_status("second");
    let (_, wake) = wb.tick_status(crate::status::STATUS_TOAST_SECS - 1.0);
    assert_eq!(
        wake,
        Some(crate::status::STATUS_TOAST_SECS),
        "a replaced status starts a fresh lifetime, not the old one's"
    );
}

#[test]
fn dismissing_the_toast_stops_its_clock() {
    let mut wb = Workbench::new(Registry::with_all());
    wb.outcome_status("Site build finished");
    wb.tick_status(0.0);
    assert!(wb.clear_status());
    assert_eq!(
        wb.tick_status(crate::status::STATUS_TOAST_SECS * 2.0),
        (false, None)
    );

    // The next status stamps at the tick it is first seen, not zero.
    wb.outcome_status("opened /site");
    let (_, wake) = wb.tick_status(100.0);
    assert_eq!(wake, Some(crate::status::STATUS_TOAST_SECS));
    assert!(
        wb.tick_status(100.0 + crate::status::STATUS_TOAST_SECS + 0.5)
            .0
    );
}

fn primary_modifiers() -> Modifiers {
    Modifiers::default().with_primary(true)
}

fn command(c: char, modifiers: Modifiers) -> KeyPress {
    KeyPress::with_modifiers(KeyInput::Command(c), modifiers)
}

fn open_palette_in_primary_hold(wb: &mut Workbench) -> Modifiers {
    let primary = primary_modifiers();
    wb.modifiers(primary);
    wb.key(&command('k', primary));
    assert!(wb.palette.open);
    primary
}

#[test]
fn continuous_primary_hold_rollover_types_leading_palette_chars() {
    let mut wb = Workbench::new(Registry::with_all());
    let primary = open_palette_in_primary_hold(&mut wb);
    wb.key(&command('b', primary));
    wb.key(&command('u', primary));
    wb.modifiers(Modifiers::default());
    for c in "ild".chars() {
        wb.key(&KeyPress::new(KeyInput::Char(c)));
    }
    assert_eq!(wb.palette.query, "build");
}

#[test]
fn release_then_repress_makes_a_later_command_chord_inert_in_the_palette() {
    let mut wb = Workbench::new(Registry::with_all());
    let primary = open_palette_in_primary_hold(&mut wb);
    wb.modifiers(Modifiers::default());
    wb.modifiers(primary);
    let inspector = wb.inspector_open;
    assert!(!wb.key(&command('i', primary)));
    assert_eq!(wb.palette.query, "");
    assert_eq!(wb.inspector_open, inspector);
    assert!(wb.palette.open);
}

#[test]
fn alt_or_counterpart_command_modifier_never_turns_a_chord_into_palette_text() {
    for extra in [true, false] {
        let mut wb = Workbench::new(Registry::with_all());
        let mut modified = open_palette_in_primary_hold(&mut wb);
        if extra {
            modified.alt = true;
        } else {
            modified.ctrl = true;
            modified.logo = true;
        }
        assert!(!wb.key(&command('i', modified)));
        assert_eq!(wb.palette.query, "", "extra modifier case {extra}");
    }
}

#[test]
fn shifted_command_chords_do_not_type_lowercase_during_rollover() {
    let mut wb = Workbench::new(Registry::with_all());
    let mut shifted = open_palette_in_primary_hold(&mut wb);
    shifted.shift = true;
    assert!(!wb.key(&command('i', shifted)));
    assert_eq!(wb.palette.query, "");
}

#[test]
fn closed_status_operation_tombstones_stay_bounded_under_many_operations() {
    let mut wb = Workbench::new(Registry::with_all());
    let mut first = None;
    let mut last = None;
    for _ in 0..104 {
        let operation = wb.begin_status_operation();
        first.get_or_insert(operation);
        last = Some(operation);
        assert!(wb.set_status_notice(StatusNotice::operation_outcome(operation, "done")));
    }
    let closed = wb.chrome.closed_operation_count();
    assert!(
        closed <= 64,
        "closed tombstones must stay bounded, {closed} remain"
    );
    // An evicted tombstone can never revive or accept a late notice.
    assert!(!wb.set_status_notice(StatusNotice::operation_outcome(
        first.unwrap(),
        "late outcome for a retired operation"
    )));
    // A tombstone still inside the bound stays causally dead too.
    assert!(!wb.set_status_notice(StatusNotice::operation_outcome(
        last.unwrap(),
        "late outcome for a retired operation"
    )));
}

#[test]
fn command_k_still_closes_the_palette_during_a_rollover_hold() {
    let mut wb = Workbench::new(Registry::with_all());
    let primary = open_palette_in_primary_hold(&mut wb);
    assert!(wb.key(&command('k', primary)));
    assert!(!wb.palette.open);
}

#[test]
fn workspace_name_is_the_root_folder_name_until_no_workspace_is_open() {
    let mut wb = Workbench::new(Registry::with_all());
    assert_eq!(wb.workspace_name(), None);
    wb.session.workspace = Some(std::path::PathBuf::from("/sites/docs"));
    assert_eq!(wb.workspace_name().as_deref(), Some("docs"));
    // A root with no file-name component falls back to the whole path.
    wb.session.workspace = Some(std::path::PathBuf::from("/"));
    assert_eq!(wb.workspace_name().as_deref(), Some("/"));
}

#[test]
fn reset_retires_inbox_messages_collected_before_the_reset_effect() {
    let mut wb = Workbench::new(Registry::with_all());
    let inbox = wb.inbox();
    assert!(inbox.send(Inbound::Effect(Box::new(FnEffect::new(
        |wb: &mut Workbench| wb.reset_project(Registry::default()),
    )))));
    assert!(inbox.send(Inbound::Envelope(cv_core::events::Envelope {
        cause: None,
        workspace: cv_core::id::WorkspaceId("ws".into()),
        snapshot_epoch: cv_core::events::SnapshotEpoch(0),
        build_id: None,
        cursor: cv_core::events::Cursor {
            session: SessionId("old-watch".into()),
            seq: 1,
        },
        event_id: cv_core::events::EventId("old-watch-ended".into()),
        payload: cv_core::events::AppEvent::Engine(
            cv_core::events::engine::EngineEvent::WatchSessionEnded {
                reason: cv_core::events::engine::WatchEndReason::Killed,
                exit: None,
            },
        ),
    },)));

    wb.drain();

    assert_eq!(wb.app.degraded, None);
    assert!(!wb.app.watch_live);
}

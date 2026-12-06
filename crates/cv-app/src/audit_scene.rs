use super::{CANARY_CORPUS, attach_engine, boot, open_broken, show, workspace_registry};
use crate::{audit, snapshot};
use cv_core::events::Envelope;
use cv_fixtures::stub_engine::StubEngine;
use cv_model::module::ProjectSnapshot;
use cv_model::workbench::Workbench;

pub(crate) fn audit(wb: &mut Workbench) {
    boot(wb);
    show(wb, "audit");
}

pub(crate) fn audit_empty(wb: &mut Workbench) {
    wb.load_snapshot(&ProjectSnapshot {
        epoch: 1,
        ..Default::default()
    });
    show(wb, "audit");
}

pub(crate) fn audit_detail(wb: &mut Workbench) {
    audit(wb);
    wb.select_row(0);
}

/// The build finished but its rendered pages are unreadable: their rules
/// disclose "not checked" instead of passing silently.
pub(crate) fn audit_degraded(wb: &mut Workbench) {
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

pub(crate) fn audit_stale(wb: &mut Workbench) {
    reset_audit_with_filters(wb, Vec::new(), None);
    boot(wb);
    inject_failed(wb, 2, Vec::new());
    show(wb, "audit");
    wb.select_row(0);
}

pub(crate) fn audit_diagnostics(wb: &mut Workbench) {
    reset_audit_with_filters(wb, Vec::new(), None);
    open_broken(wb, "broken-frontmatter");
    show(wb, "audit");
    wb.select_row(0);
}

pub(crate) fn audit_mixed(wb: &mut Workbench) {
    reset_audit_with_filters(wb, Vec::new(), None);
    boot(wb);
    inject_failed(wb, 2, vec![scene_diag(2)]);
    show(wb, "audit");
    wb.select_row(0);
}

pub(crate) fn audit_corrupted_filters(wb: &mut Workbench) {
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

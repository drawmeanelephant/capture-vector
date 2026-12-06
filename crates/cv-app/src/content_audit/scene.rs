//! Headless content-audit control/evidence scenes.
//!
//! These scenes use the same module commands, evidence notices, and fixture
//! reports as the application path. They do not spawn the audit tool.

use cv_contracts::content_audit::ReportV2;
use cv_core::events::shell::{ContentAuditRunSummary, ContentAuditTerminal};
use cv_model::command::ContentAuditJob;
use cv_model::module::{PageRecord, ProjectSnapshot};
use cv_model::modules::audit::{
    self, CONTENT_AUDIT_NAV, CONTENT_AUDIT_REPORT_KEY, CONTENT_AUDIT_RUN_KEY,
    ContentAuditCompleteRun, ContentAuditControl, ContentAuditEvidence, ContentAuditStaleness,
    ContentAuditToolState, EMPTY_STARTER_POLICY, LatestContentAudit, MemoryPolicyPort,
    PolicyFileState,
};
use cv_model::new_workspace::ShellNotice;
use cv_model::workbench::Workbench;
use std::path::PathBuf;

const WORKSPACE: &str = "/workspace/content-audit";
const RUN: &str = "content-audit-scene";

fn workspace() -> PathBuf {
    PathBuf::from(WORKSPACE)
}

fn report(case: &str) -> ReportV2 {
    let path = cv_fixtures::fixtures_root()
        .join("captures/content-audit")
        .join(case)
        .join("out/report.v2.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    ReportV2::decode(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn tool_ready() -> ContentAuditToolState {
    ContentAuditToolState::Ready {
        source: "CV_CONTENT_AUDIT_BIN".into(),
    }
}

fn port(
    tool: ContentAuditToolState,
    state: PolicyFileState,
    latest: Option<LatestContentAudit>,
) -> MemoryPolicyPort {
    MemoryPolicyPort {
        state,
        control: ContentAuditControl {
            tool,
            latest,
            latest_source: None,
            scan_error: None,
        },
        ..MemoryPolicyPort::default()
    }
}

fn present_policy() -> PolicyFileState {
    PolicyFileState::Present {
        bytes: EMPTY_STARTER_POLICY.len() as u64,
    }
}

fn ready_port() -> MemoryPolicyPort {
    port(tool_ready(), present_policy(), None)
}

fn scene_snapshot(case: &str) -> ProjectSnapshot {
    let fixture = report(case);
    let mut pages: Vec<PageRecord> = fixture
        .records
        .iter()
        .map(|record| {
            let id = record.id.clone().unwrap_or_else(|| {
                record
                    .source_path
                    .rsplit_once('.')
                    .map_or(record.source_path.as_str(), |(stem, _)| stem)
                    .to_string()
            });
            PageRecord {
                path: record.source_path.clone(),
                id,
                explicit_id: record.id.is_some(),
                ..PageRecord::default()
            }
        })
        .collect();
    pages.sort_by(|a, b| a.path.cmp(&b.path));
    ProjectSnapshot {
        epoch: 1,
        compiler: Some("boris/2026.12.0".into()),
        pages,
        ..ProjectSnapshot::default()
    }
}

fn install_scene_with_snapshot(wb: &mut Workbench, policy: MemoryPolicyPort, case: &str) {
    audit::install_policy(Box::new(policy));
    wb.reset_project(crate::workspace_registry());
    wb.session.workspace = Some(workspace());
    wb.load_snapshot(&scene_snapshot(case));
    let index = wb.registry.index_of(audit::ID).expect("audit registered");
    wb.activate(index);
    wb.set_nav(CONTENT_AUDIT_NAV);
}

fn install_scene(wb: &mut Workbench, policy: MemoryPolicyPort) {
    install_scene_with_snapshot(wb, policy, "policy-findings");
}

fn notice(wb: &mut Workbench, notice: ShellNotice) {
    wb.notices().send(notice);
    wb.drain();
}

fn complete_run(case: &str, run_id: &str) -> ContentAuditCompleteRun {
    let mut run = ContentAuditCompleteRun::new(run_id, report(case));
    run.evidence_path = Some(format!(".cv/content-audit/{run_id}/out/report.v2.json"));
    run.content_input_identity = Some("fixture-content-input".into());
    run.staleness = ContentAuditStaleness::Current;
    if run.report.delta.as_ref().is_some_and(|delta| delta.present) {
        run.delta_basis.previous_run_id = Some("content-audit-previous".into());
        run.delta_basis.previous_report_path =
            Some(".cv/content-audit/content-audit-previous/out/report.json".into());
    }
    run
}

fn merge_report(wb: &mut Workbench, case: &str, run_id: &str) {
    notice(
        wb,
        ShellNotice::ContentAuditEvidence {
            workspace: workspace(),
            evidence: ContentAuditEvidence::complete(complete_run(case, run_id)),
        },
    );
}

fn job(run_id: &str) -> ContentAuditJob {
    let mut job = ContentAuditJob::new(run_id);
    job.workspace = workspace();
    job
}

fn finish(wb: &mut Workbench, terminal: ContentAuditTerminal, detail: &str) {
    let job = job(RUN);
    let summary = ContentAuditRunSummary {
        run_id: RUN.into(),
        terminal,
        detail: detail.into(),
        command: vec!["boris-content-audit".into(), "--mode=poetry".into()],
        exit_code: match terminal {
            ContentAuditTerminal::ContractInputError => Some(4),
            ContentAuditTerminal::Refused => None,
            _ => Some(1),
        },
        duration_ms: Some(42),
        stderr_bytes: Some(detail.len() as u64),
        stderr_sha256: Some("scene-evidence".into()),
        stderr_path: Some(format!(".cv/content-audit/{RUN}/stderr.log")),
        report_path: None,
        evidence_path: Some(format!(".cv/content-audit/{RUN}")),
    };
    notice(
        wb,
        ShellNotice::ContentAuditFinished {
            job,
            actual_run_id: Some(RUN.into()),
            summary,
        },
    );
}

/// Ready tool and policy, but no completed run yet.
pub fn empty(wb: &mut Workbench) {
    install_scene(wb, ready_port());
    wb.select_key(CONTENT_AUDIT_REPORT_KEY);
}

/// A ready binary cannot run when the canonical policy is absent.
pub fn no_policy(wb: &mut Workbench) {
    install_scene(wb, port(tool_ready(), PolicyFileState::Absent, None));
    wb.select_key(CONTENT_AUDIT_RUN_KEY);
}

/// A populated latest-report reading: counts, scope, digest, delta basis,
/// and artifact locations are visible without opening external HTML.
pub fn report_summary(wb: &mut Workbench) {
    install_scene_with_snapshot(wb, ready_port(), "delta/result");
    merge_report(wb, "delta/result", RUN);
    wb.select_key(CONTENT_AUDIT_REPORT_KEY);
}

/// Findings from the typed schema-v2 report merge into the ordinary Open
/// findings view while remaining advisory.
pub fn findings(wb: &mut Workbench) {
    install_scene(wb, ready_port());
    merge_report(wb, "policy-findings", RUN);
    wb.set_nav("open");
    wb.select_row(0);
}

/// A zero-population report is explicit evidence of no audited population,
/// never a clean pass.
pub fn zero_population(wb: &mut Workbench) {
    install_scene(wb, ready_port());
    merge_report(wb, "zero-no-policy", RUN);
    wb.set_nav("open");
    wb.select_row(0);
}

/// A claimed, running worker row with cancellation available.
pub fn running(wb: &mut Workbench) {
    install_scene(wb, ready_port());
    let job = job(RUN);
    notice(
        wb,
        ShellNotice::ContentAuditStarted {
            requested: RUN.into(),
            job,
        },
    );
    wb.select_key(CONTENT_AUDIT_RUN_KEY);
}

/// Malformed policy/schema is upstream exit-4 evidence, not a local clean
/// pass and not a file-boundary refusal.
pub fn malformed_policy(wb: &mut Workbench) {
    install_scene(wb, ready_port());
    finish(
        wb,
        ContentAuditTerminal::ContractInputError,
        "boris-content-audit: malformed policy '.cv/content-audit-policy.json': InvalidJson",
    );
    wb.select_key(CONTENT_AUDIT_REPORT_KEY);
}

/// Root-input workspaces are refused before the tool starts.
pub fn root_input_refused(wb: &mut Workbench) {
    install_scene(wb, ready_port());
    finish(
        wb,
        ContentAuditTerminal::Refused,
        "root-input workspaces are unsupported: the content audit requires a named content root below the project root",
    );
    wb.select_key(CONTENT_AUDIT_REPORT_KEY);
}

/// Tool absence is disclosed inline and in command enablement.
pub fn absent_binary(wb: &mut Workbench) {
    install_scene(
        wb,
        port(
            ContentAuditToolState::Absent {
                reason: "boris-content-audit was not found; build it with scripts/fetch-content-audit.sh or set CV_CONTENT_AUDIT_BIN".into(),
            },
            present_policy(),
            None,
        ),
    );
    wb.select_key(CONTENT_AUDIT_RUN_KEY);
}

/// A discovered but unpinned binary is not silently accepted.
pub fn version_mismatch(wb: &mut Workbench) {
    install_scene(
        wb,
        port(
            ContentAuditToolState::Mismatch {
                found: "boris-content-audit/0.1.0".into(),
                want: "boris-content-audit/0.2.0".into(),
            },
            present_policy(),
            None,
        ),
    );
    wb.select_key(CONTENT_AUDIT_RUN_KEY);
}

/// Superseded/stale evidence stays visibly degraded instead of becoming the
/// current answer.
pub fn stale_report(wb: &mut Workbench) {
    let latest = LatestContentAudit {
        run_id: "content-audit-stale".into(),
        lifecycle: "finished".into(),
        report_state: "superseded".into(),
        terminal: "CompletedWithSelectedFindings".into(),
        detail: "a newer intact report exists for this audit series; this is old evidence".into(),
        evidence_path: Some(".cv/content-audit/content-audit-stale".into()),
        report_path: Some(".cv/content-audit/content-audit-stale/out/report.v2.json".into()),
        stderr_path: Some(".cv/content-audit/content-audit-stale/stderr.log".into()),
        page_family: "markdown".into(),
        collections: Vec::new(),
        policy_digest: Some(
            "82027095d755bb26c9e1a5929b989f68a2188aed0ec7845c75c631710047d966".into(),
        ),
        scope: Some("all · global".into()),
        records: Some(9),
        exceptions: Some(0),
        missing_coverage: Some(1),
        malformed_records: Some(1),
        delta_basis: Some(".cv/content-audit/content-audit-previous/out/report.json".into()),
        rule_pack_digest: None,
        findings: None,
        baseline_path: None,
    };
    install_scene(wb, port(tool_ready(), present_policy(), Some(latest)));
    wb.select_key(CONTENT_AUDIT_REPORT_KEY);
}

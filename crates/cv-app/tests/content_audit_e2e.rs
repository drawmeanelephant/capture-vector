//! Milestone end-to-end proof for content-audit integration.
//!
//! The workspace is the checked-in `content-audit-e2e` corpus: a real Boris
//! publication workspace whose audit reports were captured from the pinned
//! `boris-content-audit` binary. The subprocess in the default test is the
//! checked-in fake, but every report byte it publishes comes from those real
//! captures. This stitches the seam unit tests together: gate evidence,
//! worker orchestration, `.cv` run evidence, typed schema-v2 decode, Audit
//! rows, lifecycle persistence, and a delta rerun.

#![cfg(unix)]

mod common;

use cv_contracts::content_audit::{DeltaKind, EvidenceKind, PageFamily, ReportV2};
use cv_core::engine::{CancelToken, EngineSource, ExitClass, Verb};
use cv_engine::content_audit::{self as engine, ContentAuditIdentity, PINNED};
use cv_model::command::{ContentAuditJob, ContentAuditMode};
use cv_model::module::{ProjectSnapshot, Registry, RowModel};
use cv_model::modules::audit::{self, CONTENT_AUDIT_PACK, POLICY_PATH, RULE_PACK_PATH};
use cv_model::workbench::Workbench;
use cv_store::content_audit::{self as store, ArtifactConsistency, ExitClassification};
use cv_widgets::harness::Harness;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const FAKE: &str = include_str!("../../cv-engine/tests/fake-content-audit/boris-content-audit");
const CORPUS: &str = "content-audit-e2e";
const BASELINE: &str = "e2e/baseline";
const SCOPED: &str = "e2e/scoped";
const DELTA: &str = "e2e/delta";

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn workspace() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap().join("workspace");
    copy_tree(&fixture_root().join("corpus-src").join(CORPUS), &root);
    std::fs::create_dir_all(root.join(".cv")).unwrap();
    std::fs::copy(root.join("policy.json"), root.join(POLICY_PATH)).unwrap();
    (t, root)
}

struct FakeAudit {
    dir: tempfile::TempDir,
    identity: ContentAuditIdentity,
}

impl FakeAudit {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join(engine::exe_name());
        common::install_executable(&bin, FAKE);
        std::fs::write(
            dir.path().join("version.txt"),
            format!("{}\n", PINNED.tool_id),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("build-info.txt"),
            format!(
                "{{\"format\":\"{}\",\"schemaVersion\":\"{}\",\"version\":\"{}\",\"vcsRevision\":\"{}\"}}\n",
                PINNED.build_info_format,
                PINNED.build_info_schema_version,
                PINNED.tool_id,
                PINNED.commit
            ),
        )
        .unwrap();
        let identity = engine::gate(EngineSource::EnvOverride, &bin, dir.path(), PINNED).unwrap();
        Self { dir, identity }
    }

    fn replay(&self, case: &str) {
        let replay = self.dir.path().join("replay");
        if replay.exists() {
            std::fs::remove_dir_all(&replay).unwrap();
        }
        let capture = fixture_root().join("captures/content-audit").join(case);
        copy_tree(&capture.join("out"), &replay);
        std::fs::copy(
            capture.join("exit-code.txt"),
            self.dir.path().join("exit-code.txt"),
        )
        .unwrap();
    }

    fn argv(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("argv.log")).unwrap_or_default()
    }
}

fn harness(root: &Path) -> Harness {
    audit::install(Box::new(
        cv_app::audit::DiskPort::open(root).expect("audit lifecycle sidecar"),
    ));
    let mut wb = Workbench::new(Registry::with_all());
    wb.session.workspace = Some(root.to_path_buf());
    Harness::new(wb)
}

fn job(root: &Path, run_id: &str) -> ContentAuditJob {
    let mut job = ContentAuditJob::new(run_id);
    job.workspace = root.to_path_buf();
    job
}

fn run(h: &mut Harness, job: &ContentAuditJob, fake: &FakeAudit) {
    let worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        job.clone(),
        Some(fake.identity.clone()),
    )
    .expect("worker spawned");
    worker.join().unwrap();
    h.settle();
}

fn record(root: &Path, run_id: &str) -> store::RunRecord {
    store::scan(root)
        .unwrap()
        .into_iter()
        .find(|run| run.id == run_id)
        .unwrap_or_else(|| panic!("run {run_id} missing"))
        .record
        .unwrap()
}

fn rows(h: &Harness, nav: &str) -> Vec<RowModel> {
    let i = h.state().registry.index_of(audit::ID).unwrap();
    let module = h.state().registry.get(i).unwrap();
    (0..module.list_len(Some(nav)))
        .map(|row| module.row(Some(nav), row))
        .collect()
}

fn list_len(h: &Harness, nav: &str) -> usize {
    let i = h.state().registry.index_of(audit::ID).unwrap();
    h.state().registry.get(i).unwrap().list_len(Some(nav))
}

fn row_index(rows: &[RowModel], code: &str, subject: &str) -> usize {
    rows.iter()
        .position(|row| row.title == format!("{code} · {subject}"))
        .unwrap_or_else(|| panic!("no row {code} for {subject}: {rows:?}"))
}

fn decode_report(root: &Path, run_id: &str) -> ReportV2 {
    let path = root.join(format!(".cv/content-audit/{run_id}/out/report.v2.json"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    ReportV2::decode(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn assert_first_run(root: &Path, h: &Harness, record: &store::RunRecord) {
    let finished = record.finished.as_ref().unwrap();
    assert_eq!(finished.exit_code, Some(1));
    assert_eq!(
        finished.exit,
        ExitClassification::CompletedWithSelectedFindings,
        "exit 1 is report-bearing findings evidence, not a spawn failure"
    );
    assert_eq!(
        finished.artifacts.consistency,
        ArtifactConsistency::ConsistentWithPinnedPublication
    );
    assert!(record.previous_report.is_none());
    assert!(h.state().chrome.status.contains("selected findings"));
    assert!(
        root.join(".cv/content-audit/content-audit-e2e-1/out/report.v2.json")
            .is_file()
    );
    assert!(
        root.join(".cv/content-audit/content-audit-e2e-1/stderr.log")
            .is_file()
    );
}

fn assert_baseline_report(report: &ReportV2, record: &store::RunRecord) {
    assert_eq!(report.totals.records_discovered, 18);
    assert_eq!(report.coverage_overall.present_substantive, 2);
    assert_eq!(report.coverage_overall.present_placeholder, 1);
    assert_eq!(report.coverage_overall.missing, 1);
    assert_eq!(report.coverage_overall.malformed, 1);
    assert_eq!(report.exceptions.len(), 3);
    assert_eq!(
        report.policy_digest,
        record.policy.as_ref().unwrap().digest,
        "the evidence record and typed report bind the same real policy bytes"
    );
    assert!(
        report.records.iter().any(|record| {
            record.id.as_deref() == Some("haikus/hai-policy-mapped")
                && record
                    .evidence
                    .iter()
                    .any(|kind| kind == &EvidenceKind::Policy)
        }),
        "the fixture carries explicit policy mapping evidence"
    );
    assert!(
        report.records.iter().any(|record| {
            record.source_path == "lorelog/invalid-path-id.md" && record.id.is_none()
        }),
        "the path-like id is preserved as malformed evidence rather than corrected"
    );
    assert_eq!(report.page_family, PageFamily::Markdown);
    assert!(
        !report
            .records
            .iter()
            .any(|record| record.source_path.ends_with(".textile")),
        "the Markdown-family audit must not silently treat Textile input as audited"
    );
}

fn assert_baseline_rows(h: &Harness) {
    let open = rows(h, "open");
    let codes: BTreeSet<_> = open
        .iter()
        .map(|row| row.title.split(" · ").next().unwrap().to_string())
        .collect();
    assert_eq!(
        codes,
        BTreeSet::from([
            "content_audit_alignment_orphan".to_string(),
            "content_audit_coverage_present_placeholder".to_string(),
            "content_audit_exception_malformed_record".to_string(),
            "content_audit_exception_mapping_disagreement".to_string(),
            "content_audit_malformed_unit".to_string(),
            "content_audit_missing_coverage".to_string(),
        ])
    );
    assert_eq!(open.len(), 7, "{open:?}");
    assert_eq!(list_len(h, "blocking"), 0);
    assert!(
        cv_rules::Ruleset::v1()
            .packs()
            .iter()
            .all(|pack| pack.meta.id != CONTENT_AUDIT_PACK),
        "the publish preflight ruleset must never load the content-audit evidence pack"
    );
}

fn assert_rows_survive_rebuild(h: &mut Harness) {
    let before: BTreeSet<_> = rows(h, "open").into_iter().map(|row| row.key).collect();
    h.state_mut().load_snapshot(&ProjectSnapshot::default());
    h.settle();
    let after: BTreeSet<_> = rows(h, "open").into_iter().map(|row| row.key).collect();
    assert_eq!(
        after, before,
        "a Boris rebuild must not evict report-sourced content-audit rows"
    );
}

fn snooze_missing_row(h: &mut Harness, root: &Path) -> String {
    h.state_mut().run_command("shell.goto.audit");
    h.state_mut().set_nav("open");
    let open = rows(h, "open");
    let index = row_index(&open, "content_audit_missing_coverage", "lorelog/missing");
    let key = open[index].key.clone();
    h.state_mut().select_row(index);
    h.state_mut().run_command("audit.snooze");
    h.settle();
    let lifecycle = std::fs::read_to_string(root.join(".cv/audit/lifecycle.jsonl")).unwrap();
    assert!(
        lifecycle.contains("\"to\":\"Ignored\""),
        "the snooze did not reach the lifecycle sidecar: {lifecycle}"
    );
    key
}

fn run_scoped_rerun(h: &mut Harness, root: &Path, fake: &FakeAudit) {
    fake.replay(SCOPED);
    let mut scoped = job(root, "content-audit-e2e-scoped");
    scoped.collections = vec!["lorelog".into()];
    run(h, &scoped, fake);
    let record = record(root, "content-audit-e2e-scoped");
    assert_eq!(
        record.finished.as_ref().unwrap().exit,
        ExitClassification::CompletedWithSelectedFindings
    );
    assert!(
        record.previous_report.is_none(),
        "the collection filter is a distinct evidence series, not a delta basis"
    );
    let open = rows(h, "open");
    row_index(&open, "content_audit_alignment_orphan", "haikus/hai-orphan");
    assert_eq!(
        open.len(),
        6,
        "a scoped report must not fix rows outside its population: {open:?}"
    );
}

fn assert_delta_record(record: &store::RunRecord, fake: &FakeAudit) {
    let finished = record.finished.as_ref().unwrap();
    assert_eq!(finished.exit_code, Some(1));
    assert_eq!(
        finished.exit,
        ExitClassification::CompletedWithSelectedFindings
    );
    let previous = record.previous_report.as_ref().unwrap();
    assert_eq!(previous.run_id.as_deref(), Some("content-audit-e2e-1"));
    assert!(
        record.argv.iter().any(|arg| arg.starts_with("--previous-report=")
            && arg.contains("content-audit-e2e-1")),
        "second argv lacks the previous-report linkage: {:?}",
        record.argv
    );
    assert!(fake.argv().contains("--previous-report="));
}

fn assert_delta_report(report: &ReportV2) {
    let delta = report.delta.as_ref().expect("delta evidence");
    assert!(delta.present);
    assert_eq!(delta.previous_schema_version, 1);
    assert!(
        delta.changes.iter().any(|change| {
            change.kind == DeltaKind::CoverageChanged
                && change.record_id.as_deref() == Some("lorelog/substantive")
        }),
        "delta misses the substantive-to-missing coverage change: {:?}",
        delta.changes
    );
    assert!(
        delta.changes.iter().any(|change| {
            change.kind == DeltaKind::RemovedRecord
                && change.record_id.as_deref() == Some("haikus/hai-substantive")
        }),
        "delta misses the removed poetry row: {:?}",
        delta.changes
    );
}

fn assert_delta_rows(h: &Harness, missing_key: String) {
    let open = rows(h, "open");
    assert_eq!(open.len(), 7, "{open:?}");
    let new_missing = open[row_index(
        &open,
        "content_audit_missing_coverage",
        "lorelog/substantive",
    )]
    .key
    .clone();
    let snoozed = rows(h, "snoozed");
    assert_eq!(snoozed.len(), 1, "{snoozed:?}");
    assert_eq!(snoozed[0].key, missing_key);
    assert_eq!(
        snoozed[0].badge.as_ref().unwrap().text,
        "snoozed",
        "the rerun re-emitted the row but lifecycle persistence won"
    );

    let i = h.state().registry.index_of(audit::ID).unwrap();
    let module = h.state().registry.get(i).unwrap();
    let reading = module.reading(&new_missing);
    assert!(
        reading
            .lines
            .iter()
            .any(|line| line.label.as_deref() == Some("delta basis")),
        "the row reading does not surface delta provenance: {reading:?}"
    );
    assert!(
        reading.lines.iter().any(|line| {
            line.label.as_deref() == Some("publish")
                && line.text == "advisory — does not block publishing"
        }),
        "the row reading lost the advisory authority boundary: {reading:?}"
    );
}

#[test]
fn captured_workspace_full_run_projects_rows_persists_lifecycle_and_rerun_delta() {
    let (_t, root) = workspace();
    let fake = FakeAudit::new();
    fake.replay(BASELINE);
    let mut h = harness(&root);

    run(&mut h, &job(&root, "content-audit-e2e-1"), &fake);
    let first = record(&root, "content-audit-e2e-1");
    assert_first_run(&root, &h, &first);
    assert_baseline_report(&decode_report(&root, "content-audit-e2e-1"), &first);
    assert_baseline_rows(&h);
    assert_rows_survive_rebuild(&mut h);
    let missing_key = snooze_missing_row(&mut h, &root);
    run_scoped_rerun(&mut h, &root, &fake);

    std::fs::remove_file(root.join("content/haikus/hai-substantive.md")).unwrap();
    fake.replay(DELTA);
    run(&mut h, &job(&root, "content-audit-e2e-2"), &fake);
    assert_delta_record(&record(&root, "content-audit-e2e-2"), &fake);
    assert_delta_report(&decode_report(&root, "content-audit-e2e-2"));
    assert_delta_rows(&h, missing_key);
}

fn assert_boris_authority(root: &Path, code: &str, subject: &str) {
    let engine = cv_engine::ProcessEngine::start(cv_engine::EngineConfig::new(root))
        .expect("pinned Boris engine");
    let cancel = CancelToken::new();
    for verb in [Verb::Validate, Verb::Check] {
        let output = engine
            .run_verb(&verb, &cancel)
            .unwrap_or_else(|e| panic!("boris {}: {e}", verb.name()));
        let text = format!("{}{}", output.stdout, output.stderr);
        assert!(
            output.outcome.class() != Some(ExitClass::Ok)
                && text.contains(code)
                && text.contains(subject),
            "boris {} did not remain the compiler-diagnostic authority: {text}",
            verb.name()
        );
    }
}

fn run_live(h: &mut Harness, job: &ContentAuditJob) {
    let worker = cv_app::content_audit::spawn_content_audit(h.state_mut(), job.clone())
        .expect("live worker spawned");
    worker.join().unwrap();
    h.settle();
}

/// Live conformance for the same integrated chain. This test is intentionally
/// ignored in the default no-network/no-binary suite. Reproduce it on macOS or
/// Linux with the two pinned binaries:
///
/// ```sh
/// CV_CONTENT_AUDIT_BIN="$PWD/vendor/boris-content-audit/zig-out/bin/boris-content-audit" \
/// CV_BORIS_BIN="$PWD/vendor/boris/zig-out/bin/boris" \
/// cargo test -p cv-app --test content_audit_e2e live_pinned -- --ignored --nocapture
/// ```
///
/// `CV_CONTENT_AUDIT_BIN` is required so the app locates the exact pinned
/// audit tool through its production discovery path. `CV_BORIS_BIN` is
/// required to prove the compiler-diagnostic authority boundary on the fixture
/// workspace (and on a Textile-free variant for the path-like id) before audit
/// evidence is collected.
#[test]
#[ignore = "requires pinned CV_CONTENT_AUDIT_BIN and CV_BORIS_BIN on macOS/Linux"]
fn live_pinned_binaries_run_end_to_end_and_keep_boris_the_publication_authority() {
    let audit_bin = std::env::var_os("CV_CONTENT_AUDIT_BIN")
        .map(PathBuf::from)
        .expect("set CV_CONTENT_AUDIT_BIN to the pinned boris-content-audit binary");
    let boris_bin = std::env::var_os("CV_BORIS_BIN")
        .map(PathBuf::from)
        .expect("set CV_BORIS_BIN to the pinned Boris binary");
    assert!(audit_bin.is_file(), "{} is not a file", audit_bin.display());
    assert!(boris_bin.is_file(), "{} is not a file", boris_bin.display());

    let (_t, root) = workspace();
    assert_boris_authority(&root, "ETEXTILE", "content root mixes Textile");

    let (_compiler_t, compiler_root) = workspace();
    std::fs::remove_file(compiler_root.join("content/lorelog/textile-note.textile")).unwrap();
    assert_boris_authority(&compiler_root, "EINVALIDPATH", "lorelog/invalid-path-id.md");

    let mut h = harness(&root);
    let first = job(&root, "content-audit-live-1");
    run_live(&mut h, &first);
    let first_rec = record(&root, "content-audit-live-1");
    let first_finished = first_rec.finished.as_ref().unwrap();
    assert_eq!(first_finished.exit_code, Some(1));
    assert_eq!(
        first_finished.exit,
        ExitClassification::CompletedWithSelectedFindings
    );
    assert_eq!(
        first_finished.artifacts.consistency,
        ArtifactConsistency::ConsistentWithPinnedPublication
    );
    let first_report = decode_report(&root, "content-audit-live-1");
    assert_eq!(first_report.totals.records_discovered, 18);
    assert_eq!(first_report.coverage_overall.present_substantive, 2);
    assert_eq!(first_report.coverage_overall.missing, 1);
    assert_eq!(first_report.exceptions.len(), 3);
    assert_eq!(
        first_report.policy_digest,
        first_rec.policy.as_ref().unwrap().digest
    );
    assert!(!rows(&h, "open").is_empty());
    assert_eq!(list_len(&h, "blocking"), 0);

    std::fs::remove_file(root.join("content/haikus/hai-substantive.md")).unwrap();
    let second = job(&root, "content-audit-live-2");
    run_live(&mut h, &second);
    let second_rec = record(&root, "content-audit-live-2");
    let previous = second_rec.previous_report.as_ref().unwrap();
    assert_eq!(previous.run_id.as_deref(), Some("content-audit-live-1"));
    assert!(
        second_rec.argv.iter().any(
            |arg| arg.starts_with("--previous-report=") && arg.contains("content-audit-live-1")
        ),
        "live rerun lacks the previous-report linkage: {:?}",
        second_rec.argv
    );
    let second_report = decode_report(&root, "content-audit-live-2");
    let delta = second_report.delta.as_ref().expect("live delta evidence");
    assert!(delta.present);
    assert!(
        delta.changes.iter().any(|change| {
            change.kind == DeltaKind::CoverageChanged
                && change.record_id.as_deref() == Some("lorelog/substantive")
        }),
        "live delta misses the expected coverage change: {:?}",
        delta.changes
    );
    assert_eq!(list_len(&h, "blocking"), 0);
    let open = rows(&h, "open");
    let index = row_index(
        &open,
        "content_audit_missing_coverage",
        "lorelog/substantive",
    );
    let key = open[index].key.clone();
    let i = h.state().registry.index_of(audit::ID).unwrap();
    let reading = h.state().registry.get(i).unwrap().reading(&key);
    assert!(
        reading.lines.iter().any(|line| {
            line.label.as_deref() == Some("publish")
                && line.text == "advisory — does not block publishing"
        }),
        "live evidence lost the advisory publish boundary: {reading:?}"
    );
}

fn generic_workspace() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path())
        .unwrap()
        .join("generic-workspace");
    copy_tree(
        &fixture_root().join("corpus-src/content-audit-generic"),
        &root,
    );
    std::fs::create_dir_all(root.join(".cv")).unwrap();
    std::fs::copy(
        root.join("filed-sample.rules.json"),
        root.join(cv_model::modules::audit::RULE_PACK_PATH),
    )
    .unwrap();
    (t, root)
}

/// Live proof that production orchestration runs the pinned generic mode and
/// chains its factual delta input. Ignored by default because it requires the
/// pinned binary through the production discovery override:
///
/// ```sh
/// CV_CONTENT_AUDIT_BIN="$PWD/vendor/boris-content-audit/zig-out/bin/boris-content-audit" \
/// cargo test -p cv-app --test content_audit_e2e live_pinned_generic -- --ignored --nocapture
/// ```
#[test]
#[ignore = "requires pinned CV_CONTENT_AUDIT_BIN on macOS/Linux"]
fn live_pinned_generic_run_and_delta_rerun_produce_baseline_evidence() {
    let audit_bin = std::env::var_os("CV_CONTENT_AUDIT_BIN")
        .map(PathBuf::from)
        .expect("set CV_CONTENT_AUDIT_BIN to the pinned boris-content-audit binary");
    assert!(audit_bin.is_file(), "{} is not a file", audit_bin.display());
    let (_t, root) = generic_workspace();
    let mut h = harness(&root);

    let mut first = job(&root, "content-audit-generic-1");
    first.mode = ContentAuditMode::Generic;
    run_live(&mut h, &first);
    let first_rec = record(&root, "content-audit-generic-1");
    assert_eq!(first_rec.mode, "generic");
    assert!(
        matches!(
            first_rec.finished.as_ref().map(|f| f.exit),
            Some(
                ExitClassification::Completed
                    | ExitClassification::CompletedNoSelectedFindings
                    | ExitClassification::CompletedWithSelectedFindings
            )
        ),
        "first live generic run did not complete: {first_rec:?}"
    );
    assert!(first_rec.previous_findings.is_none());
    assert!(
        first_rec
            .argv
            .iter()
            .any(|arg| arg.starts_with("--rules=") && arg.contains(RULE_PACK_PATH)),
        "generic argv lacks confined rule-pack evidence: {:?}",
        first_rec.argv
    );

    std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("content/aphorisms/aph-001.md"))
        .and_then(|mut f| {
            std::io::Write::write_all(&mut f, b"\nContainment notes entered the record.\n")
        })
        .unwrap();
    let mut second = job(&root, "content-audit-generic-2");
    second.mode = ContentAuditMode::Generic;
    run_live(&mut h, &second);
    let second_rec = record(&root, "content-audit-generic-2");
    let link = second_rec
        .previous_findings
        .as_ref()
        .expect("same-series previous findings");
    assert_eq!(link.run_id.as_deref(), Some("content-audit-generic-1"));
    assert!(
        second_rec.argv.iter().any(|arg| {
            arg.starts_with("--previous-findings=") && arg.contains("content-audit-generic-1")
        }),
        "delta rerun lacks previous-findings argv evidence: {:?}",
        second_rec.argv
    );
    let baseline_path = root.join(".cv/content-audit/content-audit-generic-2/out/baseline.v1.json");
    let baseline = cv_contracts::source_audit::BaselineV1::decode(
        &std::fs::read(&baseline_path).expect("live baseline artifact"),
    )
    .expect("live baseline decodes at the contract boundary");
    assert!(!baseline.findings.is_empty());
    assert!(
        baseline
            .findings
            .iter()
            .any(|row| row.class.as_str() != "unknown"),
        "live baseline lacks factual delta classes"
    );
    assert_eq!(list_len(&h, "blocking"), 0);
    let content = rows(&h, audit::CONTENT_AUDIT_NAV);
    assert!(
        content.iter().any(|row| row
            .title
            .starts_with("latest generic · content-audit-generic-2")),
        "generic run status missing: {content:?}"
    );
    assert!(
        content
            .iter()
            .any(|row| row.title.starts_with("delta class ·")),
        "grouped delta worklist missing: {content:?}"
    );
}

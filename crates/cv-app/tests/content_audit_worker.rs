//! Focused orchestration tests for shell-owned content-audit workers. The
//! subprocess is the checked-in fake; report bytes replayed into `out` are
//! copied from real pinned captures, never hand-authored.

#![cfg(unix)]

mod common;

use cv_core::engine::EngineSource;
use cv_engine::content_audit::{self as engine, ContentAuditIdentity, PINNED};
use cv_model::command::{ContentAuditJob, ContentAuditMode};
use cv_model::module::Registry;
use cv_model::modules::audit::{self, POLICY_PATH, RULE_PACK_PATH};
use cv_model::workbench::Workbench;
use cv_store::content_audit::{self as store, ExitClassification, Lifecycle};
use cv_widgets::harness::Harness;
use std::path::{Path, PathBuf};

const FAKE: &str = include_str!("../../cv-engine/tests/fake-content-audit/boris-content-audit");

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

fn workspace(corpus: &str) -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap().join("workspace");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/corpus-src")
        .join(corpus);
    copy_tree(&fixture, &root);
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

    fn set(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        std::fs::write(self.dir.path().join(rel), bytes).unwrap();
    }

    fn replay(&self, case: &str) {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/captures/content-audit")
            .join(case)
            .join("out");
        copy_tree(&fixture, &self.dir.path().join("replay"));
    }

    fn argv(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("argv.log")).unwrap_or_default()
    }
}

fn harness(root: &Path) -> Harness {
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

fn audit_rows(h: &Harness, nav: &str) -> Vec<cv_model::module::RowModel> {
    let i = h.state().registry.index_of(audit::ID).unwrap();
    let module = h.state().registry.get(i).unwrap();
    (0..module.list_len(Some(nav)))
        .map(|row| module.row(Some(nav), row))
        .collect()
}

fn write_rule_pack(root: &Path) {
    std::fs::create_dir_all(root.join(".cv")).unwrap();
    std::fs::write(
        root.join(RULE_PACK_PATH),
        b"rule-pack bytes for fake-tool transport
",
    )
    .unwrap();
}

fn write_policy(root: &Path) {
    std::fs::create_dir_all(root.join(".cv")).unwrap();
    std::fs::write(
        root.join(POLICY_PATH),
        br#"{"schema_version":1,"eligible_collections":[],"poetry_collections":[]}"#,
    )
    .unwrap();
}

#[test]
fn completed_zero_exit_records_evidence_and_merges_typed_report() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.replay("policy-findings");
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    let finished = rec.finished.unwrap();
    assert_eq!(
        finished.exit,
        ExitClassification::CompletedNoSelectedFindings
    );
    assert!(rec.argv.contains(&"--format=json".to_string()));
    assert!(rec.argv.contains(&"--fail-on=structural".to_string()));
    assert!(fake.argv().contains("--format=json"));
    assert!(h.state().chrome.status.contains("no selected findings"));
    assert!(
        root.join(".cv/content-audit/content-audit-1/out/report.v2.json")
            .is_file()
    );
    assert!(
        root.join(".cv/content-audit/content-audit-1/stderr.log")
            .is_file()
    );
}

#[test]
fn exit_one_is_completed_findings_evidence_not_a_spawn_failure() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.replay("policy-findings");
    fake.set("exit-code.txt", "1\n");
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    assert_eq!(
        rec.finished.unwrap().exit,
        ExitClassification::CompletedWithSelectedFindings
    );
    assert!(h.state().chrome.status.contains("selected findings"));
}

#[test]
fn exits_two_three_and_four_do_not_publish_completion_report_evidence() {
    for code in [2, 3, 4] {
        let (_t, root) = workspace("happy");
        write_policy(&root);
        let fake = FakeAudit::new();
        fake.replay("policy-findings");
        fake.set("exit-code.txt", format!("{code}\n"));
        let mut h = harness(&root);
        let job = job(&root, "content-audit-1");
        run(&mut h, &job, &fake);

        let rec = record(&root, "content-audit-1");
        let finished = rec.finished.unwrap();
        assert_eq!(finished.exit_code, Some(code));
        assert_eq!(
            finished.artifacts.consistency,
            store::ArtifactConsistency::NotCompletionEvidence
        );
        assert!(
            !h.state()
                .chrome
                .status
                .contains("finished with selected findings")
        );
    }
}

#[test]
fn absent_policy_is_a_pre_spawn_refusal_not_a_zero_population_audit() {
    let (_t, root) = workspace("happy");
    let fake = FakeAudit::new();
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    assert!(rec.refused.is_some());
    assert!(
        !fake.argv().contains("--mode="),
        "policy refusal spawned the tool"
    );
    assert!(h.state().chrome.status.contains("zero-population"));
}

#[test]
fn root_input_workspace_is_refused_before_spawn() {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap();
    write_policy(&root);
    let fake = FakeAudit::new();
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    assert!(rec.refused.as_ref().unwrap().contains("root-input"));
    assert!(!fake.argv().contains("--mode="));
}

#[test]
fn unknown_workspace_input_format_is_recorded_as_a_truthful_refusal() {
    let (_t, root) = workspace("happy");
    let profile = root.join("boris.json");
    let text = std::fs::read_to_string(&profile).unwrap();
    std::fs::write(
        &profile,
        text.replace(
            "\"input\": \"content\",",
            "\"input\": \"content\",\n  \"input_format\": \"parchment\",",
        ),
    )
    .unwrap();
    write_policy(&root);
    let fake = FakeAudit::new();
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    assert_eq!(rec.page_family, "unknown");
    assert!(
        rec.refused
            .as_ref()
            .is_some_and(|reason| reason.contains("cannot audit truthfully")),
        "{rec:?}"
    );
    assert!(!fake.argv().contains("--mode="));
}

#[test]
fn textile_workspace_input_format_selects_the_textile_family_explicitly() {
    let (_t, root) = workspace("happy-textile");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.replay("policy-findings");
    let mut h = harness(&root);
    let mut job = job(&root, "content-audit-1");
    job.page_family = None;
    run(&mut h, &job, &fake);

    assert!(fake.argv().contains("--textile"), "{}", fake.argv());
    assert_eq!(record(&root, "content-audit-1").page_family, "textile");
}

#[test]
fn generic_workspace_page_family_is_resolved_and_non_markdown_never_spawns() {
    let (_t, root) = workspace("happy-textile");
    write_rule_pack(&root);
    let fake = FakeAudit::new();
    let mut h = harness(&root);
    let mut job = job(&root, "content-audit-1");
    job.mode = ContentAuditMode::Generic;
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    assert_eq!(rec.page_family, "textile");
    assert!(rec.refused.is_some(), "{rec:?}");
    assert!(
        !fake.argv().contains("--mode=generic"),
        "generic markdown argv must not masquerade a textile workspace: {}",
        fake.argv()
    );
}

#[test]
fn generic_unknown_workspace_input_format_is_a_truthful_refusal() {
    let (_t, root) = workspace("happy");
    let profile = root.join("boris.json");
    let text = std::fs::read_to_string(&profile).unwrap();
    std::fs::write(
        &profile,
        text.replace(
            "\"input\": \"content\",",
            "\"input\": \"content\",\n  \"input_format\": \"parchment\",",
        ),
    )
    .unwrap();
    write_rule_pack(&root);
    let fake = FakeAudit::new();
    let mut h = harness(&root);
    let mut job = job(&root, "content-audit-1");
    job.mode = ContentAuditMode::Generic;
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    assert_eq!(rec.page_family, "unknown");
    assert!(
        rec.refused
            .as_ref()
            .is_some_and(|reason| reason.contains("cannot audit truthfully")),
        "{rec:?}"
    );
    assert!(!fake.argv().contains("--mode=generic"));
}

#[test]
fn held_workspace_mutation_lock_refuses_before_spawn() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    cv_store::workspace_instance::ensure(&root).unwrap();
    let _held = cv_store::workspace_mutation::lock(&root).unwrap();
    let fake = FakeAudit::new();
    fake.replay("policy-findings");
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    let rec = record(&root, "content-audit-1");
    assert!(
        rec.refused
            .as_ref()
            .is_some_and(|reason| reason.contains("workspace is busy")),
        "{rec:?}"
    );
    assert!(!fake.argv().contains("--mode="));
}

#[test]
fn running_audit_holds_workspace_mutation_critical_section() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.set("hold", "hold\n");
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    let worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        job.clone(),
        Some(fake.identity.clone()),
    )
    .expect("worker spawned");
    for _ in 0..100 {
        if fake.argv().contains("--mode=") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let contention = cv_store::workspace_mutation::lock(&root).err();
    job.cancel.cancel();
    worker.join().unwrap();
    h.settle();

    assert_eq!(
        contention.map(|e| e.kind()),
        Some(std::io::ErrorKind::WouldBlock)
    );
}

#[test]
fn a_second_audit_is_conflict_refused_while_the_first_is_running() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.set("hold", "hold\n");
    let mut h = harness(&root);
    let first = job(&root, "content-audit-1");
    let worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        first.clone(),
        Some(fake.identity.clone()),
    )
    .expect("first worker spawned");
    for _ in 0..100 {
        if fake.argv().contains("--mode=") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let second = job(&root, "content-audit-2");
    let second_worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        second.clone(),
        Some(fake.identity.clone()),
    )
    .expect("second worker spawned");
    second_worker.join().unwrap();
    first.cancel.cancel();
    worker.join().unwrap();
    h.settle();

    let second_rec = record(&root, "content-audit-2");
    assert!(
        second_rec
            .refused
            .as_ref()
            .is_some_and(|reason| reason.contains("workspace is busy")),
        "{second_rec:?}"
    );
}

#[test]
fn deleting_and_recreating_the_workspace_never_receives_completion_evidence() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let original_instance = cv_store::workspace_instance::ensure(&root).unwrap();
    let fake = FakeAudit::new();
    fake.replay("policy-findings");
    fake.set("hold-release", "hold\n");
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    let worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        job.clone(),
        Some(fake.identity.clone()),
    )
    .expect("worker spawned");
    for _ in 0..100 {
        if fake.dir.path().join("ready").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        fake.dir.path().join("ready").exists(),
        "audit child did not start"
    );

    std::fs::remove_dir_all(&root).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    let recreated_instance = cv_store::workspace_instance::ensure(&root).unwrap();
    assert_ne!(original_instance, recreated_instance);
    fake.set("release", "release\n");
    worker.join().unwrap();
    h.settle();

    let scanned = store::scan(&root).unwrap();
    assert!(
        scanned
            .iter()
            .all(|r| r.id != "content-audit-1" || r.record.is_err()),
        "foreign run evidence was scanned: {scanned:?}"
    );
    assert!(
        !root
            .join(".cv/content-audit/content-audit-1/run.json")
            .exists()
    );
    assert!(
        h.state()
            .chrome
            .status
            .contains("workspace identity changed"),
        "{}",
        h.state().chrome.status
    );
}

#[test]
fn cancellation_kills_the_process_tree_and_records_cancelled() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.set("hold", "hold\n");
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    let worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        job.clone(),
        Some(fake.identity.clone()),
    )
    .expect("worker spawned");
    for _ in 0..100 {
        if fake.dir.path().join("argv.log").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    job.cancel.cancel();
    worker.join().unwrap();
    h.settle();

    let rec = record(&root, "content-audit-1");
    assert_eq!(rec.finished.unwrap().exit, ExitClassification::Cancelled);
    assert!(h.state().chrome.status.contains("cancelled"));
}

#[test]
fn multibyte_stderr_detail_does_not_panic_or_drop_report_evidence() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.replay("policy-findings");
    let mut line = "a".repeat(179);
    line.push('é');
    fake.set("stderr.txt", format!("{line}\n"));
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    assert!(
        h.state().chrome.status.contains("no selected findings"),
        "{}",
        h.state().chrome.status
    );
}

#[test]
fn wrong_schema_report_bytes_become_a_typed_decode_failure_not_report_evidence() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.replay("policy-findings");
    let replay = fake.dir.path().join("replay");
    std::fs::copy(replay.join("report.json"), replay.join("report.v2.json")).unwrap();
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    run(&mut h, &job, &fake);

    assert!(
        h.state().chrome.status.contains("failed typed decoding"),
        "{}",
        h.state().chrome.status
    );
    assert!(record(&root, "content-audit-1").finished.is_some());
}

#[test]
fn interrupted_running_records_are_reconstructed_when_the_lock_is_gone() {
    let (_t, root) = workspace("happy");
    write_policy(&root);
    let fake = FakeAudit::new();
    fake.set("hold", "hold\n");
    let mut h = harness(&root);
    let job = job(&root, "content-audit-1");
    let worker = cv_app::content_audit::spawn_content_audit_with(
        h.state_mut(),
        job.clone(),
        Some(fake.identity.clone()),
    )
    .expect("worker spawned");
    for _ in 0..100 {
        if root
            .join(".cv/content-audit/content-audit-1/run.json")
            .exists()
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    job.cancel.cancel();
    worker.join().unwrap();
    h.settle();
    assert!(record(&root, "content-audit-1").finished.is_some());

    let lock = store::claim_run(&root, "content-audit-crash").unwrap();
    let mut rec = store::RunRecord::started(
        "content-audit-crash",
        "poetry",
        "markdown",
        record(&root, "content-audit-1").tool,
        record(&root, "content-audit-1").source,
        cv_app::content_audit::now_ms(),
    );
    rec.report_format = "json".into();
    rec.fail_on = "structural".into();
    store::write(&lock, &rec).unwrap();
    drop(lock);
    let crashed = store::scan(&root)
        .unwrap()
        .into_iter()
        .find(|run| run.id == "content-audit-crash")
        .unwrap();
    assert_eq!(crashed.lifecycle(), Lifecycle::Interrupted);
}

#[test]
fn generic_runs_chain_previous_findings_decode_baseline_and_expose_grouped_worklists() {
    let (_t, root) = workspace("happy");
    write_rule_pack(&root);
    let fake = FakeAudit::new();
    let mut h = harness(&root);

    fake.replay("generic");
    fake.set("exit-code.txt", "0\n");
    let mut first = job(&root, "content-audit-1");
    first.mode = ContentAuditMode::Generic;
    run(&mut h, &first, &fake);

    let first_rec = record(&root, "content-audit-1");
    assert_eq!(first_rec.mode, "generic");
    assert_eq!(first_rec.report_format, "findings");
    assert!(first_rec.rule_pack.is_some());
    assert!(first_rec.previous_findings.is_none());
    let argv = fake.argv();
    assert!(argv.contains("--mode=generic\n"), "{argv}");
    assert!(argv.contains("--rules="), "{argv}");
    assert!(!argv.contains("--format="), "{argv}");
    assert!(!argv.contains("--fail-on="), "{argv}");
    assert!(!argv.contains("--policy="), "{argv}");
    assert!(
        first_rec
            .finished
            .as_ref()
            .unwrap()
            .artifact_hashes
            .iter()
            .any(|a| a.path == "findings.v1.json")
    );

    fake.replay("baseline");
    fake.set("exit-code.txt", "0\n");
    let mut second = job(&root, "content-audit-2");
    second.mode = ContentAuditMode::Generic;
    run(&mut h, &second, &fake);

    let second_rec = record(&root, "content-audit-2");
    let link = second_rec
        .previous_findings
        .expect("same-series previous findings");
    assert_eq!(link.run_id.as_deref(), Some("content-audit-1"));
    assert!(fake.argv().contains("--previous-findings="));
    assert!(
        root.join(".cv/content-audit/content-audit-2/out/baseline.v1.json")
            .is_file()
    );
    assert!(
        second_rec
            .finished
            .as_ref()
            .unwrap()
            .artifact_hashes
            .iter()
            .any(|a| a.path == "baseline.v1.json")
    );

    assert!(
        h.state().chrome.status.contains("content-audit-2 finished"),
        "{}",
        h.state().chrome.status
    );
    assert!(
        !h.state().chrome.status.contains("no selected findings"),
        "generic exit zero does not encode finding selection: {}",
        h.state().chrome.status
    );
    let open = audit_rows(&h, "open");
    assert!(
        open.iter().any(|row| row
            .title
            .starts_with("boris-content-audit-source-finding ·")),
        "generic rows missing: {open:?}"
    );
    assert_eq!(audit_rows(&h, "blocking").len(), 0);
    let content = audit_rows(&h, "content-audit");
    assert!(
        content
            .iter()
            .any(|row| row.title.starts_with("latest generic · content-audit-2")),
        "latest generic row missing: {content:?}"
    );
    for dimension in ["rule ·", "pack ·", "collection ·", "participant ·"] {
        assert!(
            content.iter().any(|row| row.title.starts_with(dimension)),
            "{dimension} worklist missing: {content:?}"
        );
    }
    assert!(
        content
            .iter()
            .any(|row| row.detail.contains("never publish blocking")),
        "worklists must not imply publish blocking: {content:?}"
    );
}

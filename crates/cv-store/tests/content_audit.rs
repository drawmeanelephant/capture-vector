//! Focused integration tests for `.cv/content-audit/` evidence.

use cv_store::content_audit as ca;
use std::path::{Path, PathBuf};

const MARKER: &[u8] = b"format=boris-content-audit\nschema_version=1\n";

fn tool_files(out: &Path, format: &str) -> Vec<PathBuf> {
    std::fs::create_dir_all(out).unwrap();
    let mut files = vec![out.join(".boris-content-audit-output")];
    std::fs::write(&files[0], MARKER).unwrap();
    if matches!(format, "json" | "all") {
        for name in ["report.json", "report.v2.json"] {
            let path = out.join(name);
            std::fs::write(&path, format!("{{\"name\":\"{name}\"}}\n")).unwrap();
            files.push(path);
        }
    }
    if matches!(format, "markdown" | "all") {
        let path = out.join("REPORT.md");
        std::fs::write(&path, "# report\n").unwrap();
        files.push(path);
    }
    if matches!(format, "html" | "all") {
        std::fs::create_dir_all(out.join("site")).unwrap();
        for rel in [
            "site/index.html",
            "site/coverage.html",
            "site/density.html",
            "site/alignment.html",
            "site/exceptions.html",
            "site/changes.html",
            "site/audit.css",
        ] {
            let path = out.join(rel);
            std::fs::write(&path, format!("artifact {rel}\n")).unwrap();
            files.push(path);
        }
    }
    files
}

fn started_record(root: &Path, id: &str, started_ms: i64, format: &str) -> ca::RunRecord {
    let tool_path = root.join("tools/boris-content-audit");
    let mut record = ca::RunRecord::started(
        id,
        "poetry",
        "markdown",
        ca::RecordedTool {
            tool_id: "boris-content-audit/0.2.0".into(),
            source: "override".into(),
            path: tool_path.display().to_string(),
            build_info_raw: Some("{\"format\":\"boris-content-audit-build-info\"}".into()),
        },
        ca::RecordedSource {
            root: root.display().to_string(),
            root_sha256: ca::path_sha256(&root.display().to_string()),
            content_root: "content".into(),
            revision: Some("test-revision".into()),
        },
        started_ms,
    );
    record.report_format = format.into();
    record.fail_on = "structural".into();
    record.collections = vec!["poems".into(), "translations".into()];
    record.argv = vec![
        "audit".into(),
        "--root".into(),
        root.display().to_string(),
        "--content-root".into(),
        "content".into(),
        "--format".into(),
        format.into(),
    ];
    record
}

fn artifact_evidence(hashes: &[ca::ArtifactHash]) -> ca::ArtifactEvidence {
    let paths: Vec<_> = hashes.iter().map(|h| h.path.clone()).collect();
    ca::ArtifactEvidence {
        consistency: ca::ArtifactConsistency::ConsistentWithPinnedPublication,
        output_transition: Some(ca::OutputTransition::AbsentToDirectory),
        expected: paths.clone(),
        present: paths,
        missing: Vec::new(),
        invalid: Vec::new(),
        same_object_at_path: Vec::new(),
        identity_unknown: Vec::new(),
    }
}

fn complete_run(root: &Path, id: &str, started_ms: i64, format: &str) -> PathBuf {
    let lock = ca::claim_run(root, id).unwrap();
    let out = lock.out();
    let artifacts = tool_files(&out, format);
    let hashes = ca::hash_tool_artifacts(&lock, &artifacts).unwrap();
    let mut record = started_record(root, id, started_ms, format);
    let (stderr_bytes, stderr_sha256) = ca::write_stderr(&lock, b"audit stderr\n").unwrap();
    record.stderr_bytes = Some(stderr_bytes);
    record.stderr_sha256 = Some(stderr_sha256);
    record.finish(ca::Finished {
        exit_code: Some(1),
        exit: ca::ExitClassification::CompletedWithSelectedFindings,
        outcome: "exited 1".into(),
        duration_ms: 25,
        artifacts: artifact_evidence(&hashes),
        artifact_hashes: hashes,
    });
    ca::write(&lock, &record).unwrap();
    out
}

#[test]
fn schema_v1_poetry_records_remain_readable_but_are_not_rewriteable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    complete_run(root, "run-v1", 100, "json");
    let path = root.join(".cv/content-audit/run-v1/run.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let object = value.as_object_mut().unwrap();
    object.insert("schema_version".into(), 1.into());
    object.remove("rule_pack");
    object.remove("previous_findings");
    std::fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    let run = ca::scan(root)
        .unwrap()
        .into_iter()
        .find(|run| run.id == "run-v1")
        .unwrap();
    let record = run.record.unwrap();
    assert_eq!(record.schema_version, 1);
    assert_eq!(record.mode, "poetry");
    assert!(record.rule_pack.is_none());

    let lock = ca::lock_run(root, "run-v1").unwrap();
    assert!(ca::write(&lock, &record).is_err());
}

#[test]
fn completed_run_round_trips_schema_metadata_stderr_and_artifacts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let out = complete_run(root, "run-001", 100, "json");

    assert!(root.join(".cv/content-audit/schema.json").is_file());
    assert!(out.join("report.json").is_file());
    assert!(
        !out.join("run.json").exists(),
        "app metadata stays outside out/"
    );
    assert!(
        !out.join("stderr.log").exists(),
        "stderr stays outside out/"
    );

    let runs = ca::scan(root).unwrap();
    assert_eq!(runs.len(), 1);
    let record = runs[0].record.as_ref().unwrap();
    assert_eq!(record.format, ca::RECORD_FORMAT);
    assert_eq!(record.schema_version, ca::RECORD_SCHEMA_VERSION);
    assert_eq!(record.tool.tool_id, "boris-content-audit/0.2.0");
    assert_eq!(record.source.content_root, "content");
    assert_eq!(record.collections, ["poems", "translations"]);
    assert_eq!(record.report_format, "json");
    assert_eq!(record.fail_on, "structural");
    assert_eq!(record.stderr_bytes, Some(13));
    assert_eq!(
        record.stderr_sha256.as_deref(),
        Some(ca::sha256_hex(b"audit stderr\n").as_str())
    );
    assert!(record.argv.iter().all(|arg| !arg.contains("token")));
    assert!(
        record
            .finished
            .as_ref()
            .unwrap()
            .artifact_hashes
            .iter()
            .all(|artifact| !Path::new(&artifact.path).is_absolute())
    );

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].lifecycle, ca::Lifecycle::Finished);
    assert_eq!(inspected[0].report.state, ca::ReportState::Intact);
}

#[test]
fn policy_and_previous_report_linkage_survive_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lock = ca::claim_run(root, "run-links").unwrap();
    let mut record = started_record(root, "run-links", 200, "json");
    let policy = root.join("policy.toml");
    std::fs::write(&policy, b"policy = true\n").unwrap();
    let policy_text = policy.display().to_string();
    record.policy = Some(ca::RecordedPolicy {
        path: policy_text.clone(),
        path_sha256: ca::path_sha256(&policy_text),
        digest: ca::sha256_hex(b"policy = true\n"),
        bytes: 14,
    });
    let previous = root.join("previous/report.json");
    let previous_text = previous.display().to_string();
    record.previous_report = Some(ca::PreviousReportLink {
        run_id: Some("run-000".into()),
        path: previous_text.clone(),
        path_sha256: ca::path_sha256(&previous_text),
        report_sha256: ca::sha256_hex(b"{}"),
        report_bytes: 2,
    });
    ca::write(&lock, &record).unwrap();
    drop(lock);

    let reopened = ca::scan(root).unwrap();
    let reopened = reopened[0].record.as_ref().unwrap();
    assert_eq!(reopened.policy.as_ref().unwrap().bytes, 14);
    assert_eq!(
        reopened.previous_report.as_ref().unwrap().run_id.as_deref(),
        Some("run-000")
    );
    assert_eq!(reopened.previous_report.as_ref().unwrap().report_bytes, 2);
}

#[test]
fn released_running_record_reopens_as_interrupted_without_rewriting_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lock = ca::claim_run(root, "run-live").unwrap();
    let record = started_record(root, "run-live", 300, "json");
    ca::write(&lock, &record).unwrap();

    let live = ca::inspect(root).unwrap();
    assert_eq!(live[0].lifecycle, ca::Lifecycle::Running);

    let before = std::fs::read(lock.dir().join(ca::RECORD)).unwrap();
    drop(lock);
    let reopened = ca::inspect(root).unwrap();
    assert_eq!(reopened[0].lifecycle, ca::Lifecycle::Interrupted);
    assert_eq!(reopened[0].report.state, ca::ReportState::NotApplicable);
    let after = std::fs::read(reopened[0].run.dir.join(ca::RECORD)).unwrap();
    assert_eq!(
        before, after,
        "reopening must not repair or finalize evidence"
    );
}

#[test]
fn per_run_lock_is_exclusive_and_collision_is_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lock = ca::claim_run(root, "run-lock").unwrap();
    assert!(matches!(
        ca::claim_run(root, "run-lock"),
        Err(ca::Error::RunExists(_))
    ));
    assert!(matches!(
        ca::lock_run(root, "run-lock"),
        Err(ca::Error::LockHeld(_))
    ));
    assert_eq!(ca::probe_run(root, "run-lock").unwrap(), ca::RunProbe::Held);
    drop(lock);
    assert_eq!(ca::probe_run(root, "run-lock").unwrap(), ca::RunProbe::Free);
    let relocked = ca::lock_run(root, "run-lock").unwrap();
    assert_eq!(relocked.run_id(), "run-lock");
}

#[test]
fn missing_primary_report_is_missing_evidence_never_a_clean_audit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let out = complete_run(root, "run-missing", 400, "json");
    std::fs::remove_file(out.join("report.v2.json")).unwrap();

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Missing);
    assert!(
        inspected[0]
            .report
            .missing
            .iter()
            .any(|path| path == "report.v2.json")
    );
    assert_ne!(inspected[0].report.state, ca::ReportState::Intact);
}

#[test]
fn classification_time_missing_generic_baseline_never_rescans_intact() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lock = ca::claim_run(root, "run-generic-missing").unwrap();
    let out = lock.out();
    std::fs::create_dir_all(&out).unwrap();
    let present = vec![
        out.join(".boris-content-audit-output"),
        out.join("findings.v1.json"),
    ];
    std::fs::write(&present[0], MARKER).unwrap();
    std::fs::write(&present[1], b"findings artifact\n").unwrap();
    let hashes = ca::hash_tool_artifacts(&lock, &present).unwrap();
    let mut record = started_record(root, "run-generic-missing", 410, "json");
    record.mode = "generic".into();
    record.report_format = "findings".into();
    record.previous_findings = Some(ca::PreviousFindingsLink {
        run_id: Some("run-generic-previous".into()),
        path: root.join("previous-findings.json").display().to_string(),
        path_sha256: ca::path_sha256(&root.join("previous-findings.json").display().to_string()),
        findings_sha256: ca::sha256_hex(b"previous"),
        findings_bytes: 8,
    });
    record.finish(ca::Finished {
        exit_code: Some(0),
        exit: ca::ExitClassification::CompletedNoSelectedFindings,
        outcome: "exited 0".into(),
        duration_ms: 25,
        artifacts: ca::ArtifactEvidence {
            consistency: ca::ArtifactConsistency::InconsistentWithPinnedPublication,
            output_transition: Some(ca::OutputTransition::AbsentToDirectory),
            expected: vec![
                ".boris-content-audit-output".into(),
                "findings.v1.json".into(),
                "baseline.v1.json".into(),
            ],
            present: vec![
                ".boris-content-audit-output".into(),
                "findings.v1.json".into(),
            ],
            missing: vec!["baseline.v1.json".into()],
            invalid: Vec::new(),
            same_object_at_path: Vec::new(),
            identity_unknown: Vec::new(),
        },
        artifact_hashes: hashes,
    });
    ca::write(&lock, &record).unwrap();
    drop(lock);

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Missing);
    assert_eq!(inspected[0].report.missing, ["baseline.v1.json"]);

    std::fs::write(out.join("baseline.v1.json"), b"late baseline\n").unwrap();
    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Corrupt);
    assert!(
        inspected[0]
            .report
            .problems
            .iter()
            .any(|problem| problem.contains("missing at process classification"))
    );
}

#[test]
fn changed_report_bytes_are_corrupt_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let out = complete_run(root, "run-corrupt", 500, "json");
    std::fs::write(out.join("report.json"), b"{\"changed\":true}\n").unwrap();

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Corrupt);
    assert!(
        inspected[0]
            .report
            .problems
            .iter()
            .any(|problem| problem.contains("report.json"))
    );
}

#[test]
fn missing_nonprimary_html_asset_is_partial_not_corrupt() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let out = complete_run(root, "run-partial", 600, "all");
    std::fs::remove_file(out.join("site/audit.css")).unwrap();

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Partial);
    assert!(
        inspected[0]
            .report
            .missing
            .iter()
            .any(|path| path == "site/audit.css")
    );
}

#[test]
fn missing_html_index_in_all_output_is_primary_missing_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let out = complete_run(root, "run-missing-html", 650, "all");
    std::fs::remove_file(out.join("site/index.html")).unwrap();

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Missing);
    assert!(
        inspected[0]
            .report
            .missing
            .iter()
            .any(|path| path == "site/index.html")
    );
}

#[test]
fn unexpected_file_inside_tool_output_is_corrupt_ownership_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let out = complete_run(root, "run-owner", 700, "json");
    std::fs::write(out.join("capture-vector-note.txt"), b"foreign\n").unwrap();
    std::fs::create_dir(out.join("foreign-dir")).unwrap();

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Corrupt);
    assert!(
        inspected[0]
            .report
            .problems
            .iter()
            .any(|problem| problem.contains("unexpected file"))
    );
}

#[test]
fn older_intact_run_in_same_series_is_superseded_by_newer_intact_run() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    complete_run(root, "run-010", 800, "json");
    complete_run(root, "run-020", 900, "json");

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].run.id, "run-010");
    assert_eq!(inspected[0].report.state, ca::ReportState::Superseded);
    assert_eq!(inspected[1].run.id, "run-020");
    assert_eq!(inspected[1].report.state, ca::ReportState::Intact);
}

#[test]
fn torn_tail_run_record_is_corrupt_evidence_and_is_not_repaired() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    complete_run(root, "run-torn", 1000, "json");
    let path = root.join(".cv/content-audit/run-torn/run.json");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.truncate(bytes.len() / 2);
    std::fs::write(&path, &bytes).unwrap();

    let inspected = ca::inspect(root).unwrap();
    assert!(inspected[0].run.record.is_err());
    assert_eq!(inspected[0].lifecycle, ca::Lifecycle::Unknown);
    assert_eq!(inspected[0].report.state, ca::ReportState::NotApplicable);
    let reread = std::fs::read(&path).unwrap();
    assert_eq!(reread, bytes, "scan must not repair torn bytes");
}

#[test]
fn stderr_sidecar_refuses_bytes_above_the_process_capture_cap() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lock = ca::claim_run(root, "run-stderr").unwrap();
    let oversize = vec![b'x'; ca::STDERR_CAP as usize + 1];
    assert!(matches!(
        ca::write_stderr(&lock, &oversize),
        Err(ca::Error::StderrTooLarge { .. })
    ));
    assert!(!lock.dir().join(ca::STDERR_LOG).exists());
}

#[test]
fn retention_prunes_oldest_terminal_runs_and_protects_latest_series_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (id, at) in [
        ("run-001", 1100),
        ("run-002", 1200),
        ("run-003", 1300),
        ("run-004", 1400),
    ] {
        complete_run(root, id, at, "json");
    }

    let outcome = ca::enforce_retention(
        root,
        ca::RetentionPolicy {
            max_runs: 1,
            max_report_bytes: u64::MAX,
            max_run_report_bytes: ca::REPORT_TREE_BYTES_CAP,
        },
    )
    .unwrap();
    assert_eq!(outcome.retained_runs, 1);
    assert_eq!(outcome.pruned, ["run-001", "run-002", "run-003"]);
    assert!(root.join(".cv/content-audit/run-004").is_dir());
    assert!(!root.join(".cv/content-audit/run-001").exists());
    assert!(!outcome.over_budget);
}

#[test]
fn publication_inconsistency_at_classification_stays_corrupt_when_bytes_are_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    complete_run(root, "run-inconsistent", 1550, "json");
    let lock = ca::lock_run(root, "run-inconsistent").unwrap();
    let mut record = ca::scan(root).unwrap().remove(0).record.unwrap();
    let finished = record.finished.as_mut().unwrap();
    finished.artifacts.consistency = ca::ArtifactConsistency::InconsistentWithPinnedPublication;
    finished.artifacts.invalid = vec![".boris-content-audit-output".into()];
    ca::write(&lock, &record).unwrap();
    drop(lock);

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Corrupt);
    assert!(
        inspected[0]
            .report
            .problems
            .iter()
            .any(|problem| problem.contains("invalid artifact at process classification"))
    );
}

#[test]
fn report_tree_above_the_documented_byte_bound_is_oversized() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lock = ca::claim_run(root, "run-oversized").unwrap();
    let out = lock.out();
    let artifacts = tool_files(&out, "json");
    std::fs::File::options()
        .write(true)
        .open(out.join("report.json"))
        .unwrap()
        .set_len(ca::REPORT_TREE_BYTES_CAP + 1)
        .unwrap();
    // Hashing 64 MiB here would only slow the test down. The large file is
    // sparse zeroes, whose digest is constant; the small files are hashed
    // normally so the record still matches the tree byte-for-byte.
    let hashes: Vec<_> = artifacts
        .iter()
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            let bytes = std::fs::metadata(path).unwrap().len();
            let sha256 = if name == "report.json" {
                "91990977345985aaf03af1358f4f989d7eaf985b58529efb72f613c588f6599a".into()
            } else {
                ca::sha256_hex(&std::fs::read(path).unwrap())
            };
            ca::ArtifactHash {
                path: name,
                sha256,
                bytes,
            }
        })
        .collect();
    let mut record = started_record(root, "run-oversized", 1600, "json");
    record.finish(ca::Finished {
        exit_code: Some(1),
        exit: ca::ExitClassification::CompletedWithSelectedFindings,
        outcome: "exited 1".into(),
        duration_ms: 25,
        artifacts: artifact_evidence(&hashes),
        artifact_hashes: hashes,
    });
    ca::write(&lock, &record).unwrap();
    drop(lock);

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Oversized);
    assert!(inspected[0].report.bytes > ca::REPORT_TREE_BYTES_CAP);
}

#[cfg(unix)]
#[test]
fn symlinked_namespace_and_tool_output_are_refused_or_corrupt() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let out = complete_run(root, "run-links-refused", 1500, "json");
    std::os::unix::fs::symlink("/tmp", out.join("extra-link")).unwrap();
    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected[0].report.state, ca::ReportState::Corrupt);
    assert!(
        inspected[0]
            .report
            .problems
            .iter()
            .any(|problem| problem.contains("symlink"))
    );

    let other = tempfile::tempdir().unwrap();
    let victim = tempfile::tempdir().unwrap();
    std::fs::create_dir(other.path().join(".cv")).unwrap();
    std::os::unix::fs::symlink(victim.path(), other.path().join(".cv/content-audit")).unwrap();
    assert!(matches!(ca::scan(other.path()), Err(ca::Error::Symlink(_))));
}

#[test]
fn a_different_source_root_does_not_supersede_the_same_configuration_series() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    complete_run(root, "run-other-source", 1700, "json");
    let first_lock = ca::lock_run(root, "run-other-source").unwrap();
    let mut first = ca::scan(root).unwrap().remove(0).record.unwrap();
    let other = root.join("other-source").display().to_string();
    first.source.root_sha256 = ca::path_sha256(&other);
    first.source.root = other;
    ca::write(&first_lock, &first).unwrap();
    drop(first_lock);

    complete_run(root, "run-original-source", 1800, "json");

    let inspected = ca::inspect(root).unwrap();
    assert_eq!(inspected.len(), 2);
    assert!(
        inspected
            .iter()
            .all(|run| run.report.state == ca::ReportState::Intact),
        "different audited source roots are distinct evidence series: {:?}",
        inspected
            .iter()
            .map(|run| (run.run.id.clone(), run.report.state))
            .collect::<Vec<_>>()
    );
}

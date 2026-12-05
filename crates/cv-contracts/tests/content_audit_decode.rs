//! Decode tests for real pinned `boris-content-audit` captures. The JSON in
//! these fixtures is tool output only; mutations in negative tests start from
//! those bytes and never replace the captures.

use cv_contracts::content_audit::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/captures/content-audit")
}

fn read(rel: &str) -> Vec<u8> {
    std::fs::read(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn v2(rel: &str) -> ReportV2 {
    ReportV2::decode(&read(&format!("{rel}/out/report.v2.json")))
        .unwrap_or_else(|e| panic!("{rel}/out/report.v2.json: {e}"))
}

fn v1(rel: &str) -> PreviousReport {
    PreviousReport::decode(&read(&format!("{rel}/out/report.json")))
        .unwrap_or_else(|e| panic!("{rel}/out/report.json: {e}"))
}

fn mutate(rel: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut value: serde_json::Value =
        serde_json::from_slice(&read(&format!("{rel}/out/report.v2.json"))).unwrap();
    edit(&mut value);
    serde_json::to_vec(&value).unwrap()
}

fn mutate_v1(rel: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut value: serde_json::Value =
        serde_json::from_slice(&read(&format!("{rel}/out/report.json"))).unwrap();
    edit(&mut value);
    serde_json::to_vec(&value).unwrap()
}

#[test]
fn every_captured_report_decodes_with_pinned_tool_provenance() {
    for rel in [
        "clean",
        "policy-findings",
        "malformed-record",
        "mapping-disagreement",
        "duplicate-id",
        "filtered-collections",
        "zero-no-policy",
        "delta/baseline",
        "delta/result",
        "e2e/baseline",
        "e2e/scoped",
        "e2e/delta",
    ] {
        let report = v2(rel);
        assert_eq!(report.format_id, FORMAT_ID, "{rel}");
        assert_eq!(report.schema_version, V2_SCHEMA_VERSION, "{rel}");
        assert_eq!(report.tool.id, TOOL_ID, "{rel}");
        assert_eq!(report.tool.version, "0.2.0", "{rel}");
        assert_eq!(report.tool.release_id, "boris-content-audit/0.2.0", "{rel}");
        assert_eq!(report.tool.boris_grammar_pin, "v2026.11.0", "{rel}");
        assert_eq!(report.page_family, PageFamily::Markdown, "{rel}");
        assert_eq!(report.mode, AuditMode::Poetry, "{rel}");
        assert_eq!(report.source_root_label, "content", "{rel}");
        let legacy = v1(rel);
        assert_eq!(legacy.format_id, FORMAT_ID, "{rel}");
        assert_eq!(legacy.schema_version, V1_SCHEMA_VERSION, "{rel}");
        assert_eq!(legacy.tool_version, "0.2.0", "{rel}");
    }
}

#[test]
fn clean_capture_decodes_the_mapped_population() {
    let report = v2("clean");
    assert_eq!(report.totals.records_discovered, 2);
    assert_eq!(report.totals.source_records, 1);
    assert_eq!(report.totals.poetry_records, 1);
    assert_eq!(report.coverage_overall.present_substantive, 1);
    assert!(report.delta.is_none());
    let source = report
        .records
        .iter()
        .find(|r| r.id.as_deref() == Some("lorelog/llg-100"))
        .unwrap();
    let coverage = source.coverage.as_ref().unwrap();
    assert_eq!(coverage[0].type_name, "haiku");
    assert_eq!(coverage[0].state, CoverageState::PresentSubstantive);
    let poem = report
        .records
        .iter()
        .find(|r| r.id.as_deref() == Some("haikus/hai-100"))
        .unwrap();
    assert_eq!(poem.alignment, Some(AlignmentStatus::Mapped));
    assert_eq!(poem.evidence, [EvidenceKind::Parent]);
}

#[test]
fn policy_findings_capture_decodes_editorial_states_without_exceptions() {
    let report = v2("policy-findings");
    assert!(report.exceptions.is_empty());
    let states: BTreeSet<_> = report
        .records
        .iter()
        .filter_map(|r| r.coverage.as_ref())
        .flatten()
        .map(|c| c.state.as_str())
        .collect();
    assert_eq!(
        states.iter().copied().collect::<Vec<_>>(),
        [
            "malformed",
            "missing",
            "present_empty",
            "present_placeholder"
        ]
    );
}

#[test]
fn policy_findings_missing_worklist_malformed_details_and_orphan_decode() {
    let report = v2("policy-findings");
    assert_eq!(report.missing_coverage.len(), 1);
    let missing = &report.missing_coverage[0];
    assert_eq!(missing.owner, "lorelog/missing");
    assert_eq!(missing.state, CoverageState::Missing);
    let malformed = report
        .records
        .iter()
        .find(|r| r.id.as_deref() == Some("haikus/hai-malformed-unit"))
        .unwrap();
    let detail = &malformed.malformed_unit_details[0];
    assert_eq!(detail.unit_index, 0);
    assert_eq!(detail.start_line, 7);
    assert_eq!(detail.end_line, 10);
    assert_eq!(detail.expected_shape.kind, VerseShapeKind::LineBlock);
    assert_eq!(detail.expected_shape.lines, 3);
    assert_eq!(detail.observed_shape.lines, 4);
    let orphan = report
        .alignment
        .records
        .iter()
        .find(|r| r.id == "haikus/hai-orphan")
        .unwrap();
    assert_eq!(orphan.status, AlignmentStatus::Orphan);
    assert_eq!(orphan.owner, None);
    let draft = report
        .records
        .iter()
        .find(|r| r.id.as_deref() == Some("lorelog/draft"))
        .unwrap();
    assert_eq!(draft.coverage.as_ref().unwrap().len(), 0);
}

#[test]
fn malformed_record_capture_decodes_null_id_and_structural_participants() {
    assert_eq!(
        String::from_utf8(read("malformed-record/exit-code.txt")).unwrap(),
        "1\n"
    );
    let report = v2("malformed-record");
    assert_eq!(report.totals.malformed_records, 1);
    assert_eq!(report.records[0].id, None);
    assert_eq!(report.records[0].kind, RecordKind::Other);
    let exception = &report.exceptions[0];
    assert_eq!(exception.rule_id, ExceptionRule::MalformedRecord);
    assert_eq!(exception.severity, ExceptionSeverity::Structural);
    assert_eq!(exception.subject, "lorelog/unclosed.md");
    assert_eq!(
        exception.participants[0].source_path.as_deref(),
        Some("lorelog/unclosed.md")
    );
}

#[test]
fn mapping_and_duplicate_captures_decode_typed_alignment_and_participants() {
    let disagreement = v2("mapping-disagreement");
    let exception = &disagreement.exceptions[0];
    assert_eq!(exception.rule_id, ExceptionRule::MappingDisagreement);
    assert_eq!(
        exception
            .participants
            .iter()
            .map(|p| p.role.as_str())
            .collect::<Vec<_>>(),
        ["poetry", "owner", "owner"]
    );
    assert_eq!(
        disagreement.alignment.records[0].status,
        AlignmentStatus::MappingDisagreement
    );

    let duplicate = v2("duplicate-id");
    assert_eq!(
        duplicate.identity.duplicate_canonical_ids,
        ["lorelog/Owner"]
    );
    for rule in [
        ExceptionRule::AmbiguousMapping,
        ExceptionRule::DuplicateId,
        ExceptionRule::DuplicateMapping,
    ] {
        assert!(
            duplicate.exceptions.iter().any(|e| e.rule_id == rule),
            "{rule:?}"
        );
    }
    let duplicate_mapping = duplicate
        .exceptions
        .iter()
        .find(|e| e.rule_id == ExceptionRule::DuplicateMapping)
        .unwrap();
    let paths: BTreeSet<_> = duplicate_mapping
        .participants
        .iter()
        .filter_map(|p| p.source_path.as_deref())
        .collect();
    assert_eq!(
        paths.iter().copied().collect::<Vec<_>>(),
        ["lorelog/Owner.md", "lorelog/Shadow.md"]
    );
    assert_eq!(
        duplicate.alignment.records[0].status,
        AlignmentStatus::DuplicateMapping
    );
}

#[test]
fn filtered_capture_decodes_scoped_totals_and_filter_identity() {
    let report = v2("filtered-collections");
    assert_eq!(report.collection_filter, ["alpha"]);
    assert_eq!(
        report.scope.type_name,
        ScopeType::SourceCollectionAndMappedPoetry
    );
    assert_eq!(report.scope.totals, ScopeTotals::Scoped);
    assert_eq!(report.scope.collections.as_ref().unwrap(), &["alpha"]);
    assert!(
        report
            .scope
            .note
            .as_deref()
            .unwrap()
            .contains("every total")
    );
    assert_eq!(report.totals.records_discovered, 2);
    assert!(
        report
            .records
            .iter()
            .all(|r| r.collection == "alpha" || r.collection == "haikus")
    );
    assert!(
        report
            .records
            .iter()
            .any(|r| r.id.as_deref() == Some("haikus/alpha"))
    );
    assert!(
        !report
            .records
            .iter()
            .any(|r| r.id.as_deref() == Some("haikus/beta"))
    );
}

#[test]
fn zero_policy_capture_is_zero_population_not_clean_content() {
    let report = v2("zero-no-policy");
    assert_eq!(
        report.policy_digest,
        "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
    );
    assert_eq!(report.totals.records_discovered, 2);
    assert_eq!(report.totals.other_records, 2);
    assert_eq!(report.coverage_overall.expected, 0);
    assert!(report.exceptions.is_empty());
    assert!(report.records.iter().all(|r| r.kind == RecordKind::Other));
}

#[test]
fn delta_capture_decodes_structured_v2_rows_and_legacy_v1_rows() {
    assert!(v2("delta/baseline").delta.is_none());
    let result = v2("delta/result");
    let delta = result.delta.as_ref().unwrap();
    assert!(delta.present);
    assert_eq!(delta.previous_schema_version, 1);
    let coverage = delta
        .changes
        .iter()
        .find(|c| c.kind == DeltaKind::CoverageChanged)
        .unwrap();
    assert_eq!(coverage.record_id.as_deref(), Some("lorelog/llg-100"));
    assert_eq!(coverage.source_path, "lorelog/llg-100.md");
    assert_eq!(
        coverage.from_coverage.as_ref().unwrap()[0].state,
        CoverageState::PresentSubstantive
    );
    assert_eq!(
        coverage.to_coverage.as_ref().unwrap()[0].state,
        CoverageState::Missing
    );
    assert!(
        delta
            .changes
            .iter()
            .any(|c| c.kind == DeltaKind::RemovedRecord)
    );

    let legacy = v1("delta/result").delta.unwrap();
    let legacy_coverage = legacy
        .changes
        .iter()
        .find(|c| c.kind == DeltaKind::CoverageChanged)
        .unwrap();
    assert_eq!(
        legacy_coverage.from.as_deref(),
        Some("haiku:present_substantive")
    );
    assert_eq!(legacy_coverage.to.as_deref(), Some("haiku:missing"));
}

#[test]
fn wrong_format_schema_and_tool_family_fail_closed() {
    let wrong_format = mutate("clean", |v| v["format_id"] = serde_json::json!("boris"));
    assert!(matches!(
        ReportV2::decode(&wrong_format),
        Err(DecodeError::UnknownFormat { .. })
    ));
    let wrong_schema = mutate("clean", |v| v["schema_version"] = serde_json::json!(3));
    assert!(matches!(
        ReportV2::decode(&wrong_schema),
        Err(DecodeError::UnsupportedSchemaVersion { found: 3, .. })
    ));
    let wrong_tool = mutate("clean", |v| {
        v["tool"]["id"] = serde_json::json!("other-tool")
    });
    assert!(matches!(
        ReportV2::decode(&wrong_tool),
        Err(DecodeError::UnknownToolFamily {
            field: "tool.id",
            ..
        })
    ));
    let wrong_release = mutate("clean", |v| {
        v["tool"]["release_id"] = serde_json::json!("other-tool/0.2.0")
    });
    assert!(matches!(
        ReportV2::decode(&wrong_release),
        Err(DecodeError::UnknownToolFamily {
            field: "tool.release_id",
            ..
        })
    ));
    let inconsistent = mutate("clean", |v| {
        v["tool"]["release_id"] = serde_json::json!("boris-content-audit/9.9.9")
    });
    assert!(matches!(
        ReportV2::decode(&inconsistent),
        Err(DecodeError::InconsistentToolProvenance { .. })
    ));
}

#[test]
fn additive_fields_and_unknown_vocabularies_decode_explicitly() {
    let bytes = mutate("clean", |v| {
        v["future_top_level"] = serde_json::json!(true);
        v["records"][0]["alignment"] = serde_json::json!("future_alignment");
        v["records"][0]["evidence"] = serde_json::json!(["parent", "future_evidence"]);
        v["records"][1]["coverage"][0]["state"] = serde_json::json!("future_coverage");
    });
    let report = ReportV2::decode(&bytes).unwrap();
    assert!(report.extra.contains_key("future_top_level"));
    assert!(matches!(
        report.records[0].alignment,
        Some(AlignmentStatus::Unknown(ref s)) if s == "future_alignment"
    ));
    assert!(matches!(
        report.records[0].evidence[1],
        EvidenceKind::Unknown(ref s) if s == "future_evidence"
    ));
    assert!(matches!(
        report.records[1].coverage.as_ref().unwrap()[0].state,
        CoverageState::Unknown(ref s) if s == "future_coverage"
    ));
}

#[test]
fn schema_v2_required_nullable_keys_cannot_be_omitted() {
    for key in [
        "id",
        "status",
        "poetry_type",
        "alignment",
        "owner",
        "coverage",
    ] {
        let bytes = mutate("clean", |v| {
            v["records"][0].as_object_mut().unwrap().remove(key);
        });
        let err = ReportV2::decode(&bytes).unwrap_err();
        assert!(
            matches!(err, DecodeError::Json(ref e) if e.to_string().contains("missing field")),
            "records[0].{key}: {err}"
        );
    }

    for key in ["source_revision", "delta"] {
        let bytes = mutate("clean", |v| {
            v.as_object_mut().unwrap().remove(key);
        });
        let err = ReportV2::decode(&bytes).unwrap_err();
        assert!(
            matches!(err, DecodeError::Json(ref e) if e.to_string().contains("missing field")),
            "{key}: {err}"
        );
    }

    let missing_alignment_owner = mutate("clean", |v| {
        v["alignment"]["records"][0]
            .as_object_mut()
            .unwrap()
            .remove("owner");
    });
    assert!(matches!(
        ReportV2::decode(&missing_alignment_owner),
        Err(DecodeError::Json(_))
    ));

    let missing_delta_record_id = mutate("delta/result", |v| {
        v["delta"]["changes"][0]
            .as_object_mut()
            .unwrap()
            .remove("record_id");
    });
    assert!(matches!(
        ReportV2::decode(&missing_delta_record_id),
        Err(DecodeError::Json(_))
    ));
}

#[test]
fn schema_v2_coverage_shape_matches_record_kind() {
    let source_without_coverage = mutate("clean", |v| {
        let row = v["records"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["kind"] == "source")
            .unwrap();
        row["coverage"] = serde_json::Value::Null;
    });
    assert!(matches!(
        ReportV2::decode(&source_without_coverage),
        Err(DecodeError::InvalidV2Report(_))
    ));

    let poetry_with_coverage = mutate("clean", |v| {
        let rows = v["records"].as_array_mut().unwrap();
        let coverage = rows.iter().find(|row| row["kind"] == "source").unwrap()["coverage"].clone();
        let row = rows.iter_mut().find(|row| row["kind"] == "poetry").unwrap();
        row["coverage"] = coverage;
    });
    assert!(matches!(
        ReportV2::decode(&poetry_with_coverage),
        Err(DecodeError::InvalidV2Report(_))
    ));

    let other_with_coverage = mutate("zero-no-policy", |v| {
        v["records"][0]["coverage"] = serde_json::json!([]);
    });
    assert!(matches!(
        ReportV2::decode(&other_with_coverage),
        Err(DecodeError::InvalidV2Report(_))
    ));
}

#[test]
fn dead_reference_is_not_a_per_record_alignment_status() {
    let bytes = mutate("clean", |v| {
        v["records"][0]["alignment"] = serde_json::json!("dead_reference");
    });
    let report = ReportV2::decode(&bytes).unwrap();
    assert!(matches!(
        report.records[0].alignment,
        Some(AlignmentStatus::Unknown(ref s)) if s == "dead_reference"
    ));

    let bytes = mutate_v1("clean", |v| {
        v["records"][0]["alignment"] = serde_json::json!("dead_reference");
    });
    let report = PreviousReport::decode(&bytes).unwrap();
    assert!(matches!(
        report.validate_for_delta(&identity_for(&report)),
        Err(DeltaValidationError::MalformedPreviousReport(_))
    ));
}

#[test]
fn schema_v1_previous_report_rejects_record_counts_outside_upstream_integer_range() {
    for key in [
        "verse_units",
        "placeholder_units",
        "substantive_units",
        "malformed_units",
    ] {
        let bytes = mutate_v1("clean", |v| {
            v["records"][0][key] = serde_json::json!(9223372036854775808_u64);
        });
        let report = PreviousReport::decode(&bytes).unwrap();
        assert!(matches!(
            report.validate_for_delta(&identity_for(&report)),
            Err(DeltaValidationError::MalformedPreviousReport(_))
        ));
    }

    let boundary = mutate_v1("clean", |v| {
        v["records"][0]["verse_units"] = serde_json::json!(i64::MAX);
    });
    let report = PreviousReport::decode(&boundary).unwrap();
    report.validate_for_delta(&identity_for(&report)).unwrap();
}

fn identity_for(report: &PreviousReport) -> DeltaIdentity {
    DeltaIdentity {
        source_root_label: report.source_root_label.clone(),
        policy_digest: report.policy_digest.clone(),
        collection_filter: report.collection_filter.clone(),
    }
}

#[test]
fn schema_v1_previous_report_validates_delta_identity_and_strict_shape() {
    let report = v1("clean");
    report.validate_for_delta(&identity_for(&report)).unwrap();

    let mut wrong_digest = identity_for(&report);
    wrong_digest.policy_digest = "0".repeat(64);
    assert_eq!(
        report.validate_for_delta(&wrong_digest),
        Err(DeltaValidationError::PolicyIdentityMismatch)
    );
    let mut wrong_root = identity_for(&report);
    wrong_root.source_root_label = "other".into();
    assert!(matches!(
        report.validate_for_delta(&wrong_root),
        Err(DeltaValidationError::SourceRootMismatch { .. })
    ));
    let mut wrong_filter = identity_for(&report);
    wrong_filter.collection_filter = vec!["alpha".into()];
    assert!(matches!(
        report.validate_for_delta(&wrong_filter),
        Err(DeltaValidationError::CollectionFilterMismatch { .. })
    ));

    let mut reordered = report.clone();
    reordered.collection_filter = vec!["beta".into(), "alpha".into()];
    let identity = DeltaIdentity {
        collection_filter: vec!["alpha".into(), "beta".into()],
        ..identity_for(&reordered)
    };
    reordered.validate_for_delta(&identity).unwrap();

    let mut duplicated = report.clone();
    duplicated.collection_filter = vec!["beta".into(), "alpha".into(), "beta".into()];
    let identity = DeltaIdentity {
        collection_filter: vec!["alpha".into(), "beta".into()],
        ..identity_for(&duplicated)
    };
    assert!(matches!(
        duplicated.validate_for_delta(&identity),
        Err(DeltaValidationError::CollectionFilterMismatch { .. })
    ));
}

#[test]
fn schema_v1_identity_null_is_rejected_as_malformed_previous_report_input() {
    let bytes = mutate_v1("clean", |v| {
        v["identity"] = serde_json::Value::Null;
    });
    assert!(
        matches!(PreviousReport::decode(&bytes), Err(DecodeError::Json(_))),
        "explicit identity null must not decode as an absent identity"
    );

    let absent = mutate_v1("clean", |v| {
        v.as_object_mut().unwrap().remove("identity");
    });
    let report = PreviousReport::decode(&absent).unwrap();
    report.validate_for_delta(&identity_for(&report)).unwrap();
}

#[test]
fn schema_v1_strict_input_rejects_missing_keys_unknown_vocabularies_and_duplicate_paths() {
    let missing_key = mutate_v1("clean", |v| {
        v["records"][0].as_object_mut().unwrap().remove("status");
    });
    assert!(matches!(
        PreviousReport::decode(&missing_key),
        Err(DecodeError::InvalidPreviousReport(_))
    ));

    let unknown_evidence = mutate_v1("clean", |v| {
        v["records"][0]["evidence"] = serde_json::json!(["future_evidence"]);
    });
    let report = PreviousReport::decode(&unknown_evidence).unwrap();
    assert!(matches!(
        report.validate_for_delta(&identity_for(&report)),
        Err(DeltaValidationError::MalformedPreviousReport(_))
    ));

    let duplicate_path = mutate_v1("clean", |v| {
        let row = v["records"][0].clone();
        v["records"].as_array_mut().unwrap().push(row);
    });
    let report = PreviousReport::decode(&duplicate_path).unwrap();
    assert!(matches!(
        report.validate_for_delta(&identity_for(&report)),
        Err(DeltaValidationError::MalformedPreviousReport(_))
    ));
}

#[test]
fn captured_reports_and_success_transcripts_carry_no_host_paths() {
    for rel in [
        "clean",
        "policy-findings",
        "malformed-record",
        "mapping-disagreement",
        "duplicate-id",
        "filtered-collections",
        "zero-no-policy",
        "delta/baseline",
        "delta/result",
        "e2e/baseline",
        "e2e/scoped",
        "e2e/delta",
    ] {
        for file in [
            "out/report.json",
            "out/report.v2.json",
            "stdout.txt",
            "stderr.txt",
        ] {
            let text = String::from_utf8(read(&format!("{rel}/{file}"))).unwrap();
            for forbidden in [
                concat!("/", "Users/"),
                "/private/tmp/",
                "/var/folders/",
                "target/content-audit-capture",
            ] {
                assert!(
                    !text.contains(forbidden),
                    "{rel}/{file} contains {forbidden}"
                );
            }
        }
    }
}

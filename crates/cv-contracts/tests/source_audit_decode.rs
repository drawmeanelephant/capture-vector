//! Decode tests for real pinned generic source-audit captures. Mutations in
//! negative tests start from captured bytes and never replace the captures.

use cv_contracts::source_audit::*;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/captures/content-audit")
}

fn read(rel: &str) -> Vec<u8> {
    std::fs::read(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn findings(rel: &str) -> FindingsV1 {
    FindingsV1::decode(&read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn baseline(rel: &str) -> BaselineV1 {
    BaselineV1::decode(&read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn mutate(rel: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut value: serde_json::Value = serde_json::from_slice(&read(rel)).unwrap();
    edit(&mut value);
    serde_json::to_vec(&value).unwrap()
}

#[test]
fn every_captured_generic_artifact_decodes_with_pinned_tool_provenance() {
    for rel in [
        "generic/out/findings.v1.json",
        "generic-reviewed/out/findings.v1.json",
        "populations/out/findings.v1.json",
        "mechanisms/out/findings.v1.json",
        "baseline/out/findings.v1.json",
        "baseline-continued/out/findings.v1.json",
    ] {
        let doc = findings(rel);
        assert_eq!(doc.format, FINDINGS_FORMAT, "{rel}");
        assert_eq!(doc.schema_version, SCHEMA_VERSION, "{rel}");
        assert_eq!(doc.tool.release_id, "boris-content-audit/0.2.0", "{rel}");
        assert_eq!(doc.tool.version, "0.2.0", "{rel}");
        assert_eq!(doc.source.content_root, "content", "{rel}");
        assert_eq!(doc.source.page_family, PageFamily::Markdown, "{rel}");
        let provenance = doc.provenance.as_ref().expect(rel);
        assert_eq!(provenance.engine.release_id, doc.tool.release_id, "{rel}");
        assert!(provenance.engine.findings_revision >= 5, "{rel}");
    }
    for rel in [
        "baseline/out/baseline.v1.json",
        "baseline-continued/out/baseline.v1.json",
    ] {
        let doc = baseline(rel);
        assert_eq!(doc.format, BASELINE_FORMAT, "{rel}");
        assert_eq!(doc.schema_version, SCHEMA_VERSION, "{rel}");
        assert_eq!(doc.tool.release_id, "boris-content-audit/0.2.0", "{rel}");
    }
}

#[test]
fn generic_capture_preserves_exact_source_navigation_and_blocking_intent() {
    let doc = findings("generic/out/findings.v1.json");
    assert!(doc.summary.blocking_intent_findings > 0);
    let finding = doc
        .findings
        .iter()
        .find(|f| f.rule_id == "aphorism-generic-endings" && f.blocking_intent)
        .unwrap();
    assert_eq!(finding.subject.kind, SubjectKind::Sentence);
    assert!(finding.evidence_digest.is_some());
    let occurrence = &finding.occurrences[0];
    assert_eq!(occurrence.location.path, "aphorisms/aph-001.md");
    assert_eq!(
        occurrence.location.record_id.as_deref(),
        Some("aphorisms/APH-0001")
    );
    assert_eq!(occurrence.location.collection, "aphorisms");
    assert!(occurrence.location.byte_start < occurrence.location.byte_end);
    assert_eq!(occurrence.location.line_start, occurrence.location.line_end);
    assert!(occurrence.location.column >= 1);
    assert!(occurrence.memberships.is_empty());
}

#[test]
fn populations_capture_separates_physical_occurrences_from_logical_populations() {
    let doc = findings("populations/out/findings.v1.json");
    let populations = doc.populations.as_ref().unwrap();
    assert!(populations.population_count > 0);
    let population = populations
        .list
        .iter()
        .find(|p| p.population_id == "haiku-companions:haikus/HAI-0004")
        .unwrap();
    assert_eq!(population.status, PopulationStatus::Resolved);
    assert_eq!(population.copy, Some(PopulationCopy::Exact));
    assert_eq!(population.members.len(), 2);
    assert_eq!(population.members[0].role, PopulationRole::Standalone);
    assert_eq!(population.members[1].role, PopulationRole::Embedded);

    let finding = doc
        .findings
        .iter()
        .find(|f| {
            f.subject.kind == SubjectKind::Population && f.subject.text == population.population_id
        })
        .unwrap();
    assert_eq!(finding.occurrences.len(), 2);
    assert!(
        finding
            .occurrences
            .iter()
            .flat_map(|o| &o.memberships)
            .any(|m| m.population_id == population.population_id
                && m.role == PopulationRole::Embedded)
    );
    assert!(population.members.iter().all(|m| m.byte_start < m.byte_end));
}

#[test]
fn mechanisms_capture_decodes_later_revision_evidence_without_semantics() {
    let doc = findings("mechanisms/out/findings.v1.json");
    let kinds: std::collections::BTreeSet<_> = doc
        .findings
        .iter()
        .map(|f| f.subject.kind.as_str())
        .collect();
    for kind in [
        "passage_pair",
        "phrase",
        "placeholder",
        "link_target",
        "feature",
    ] {
        assert!(kinds.contains(kind), "{kind}");
    }
    let near = doc
        .findings
        .iter()
        .find(|f| f.subject.kind == SubjectKind::PassagePair)
        .unwrap();
    assert!(near.matches.as_ref().is_some_and(|m| !m.is_empty()));
    assert_eq!(
        near.matches_listed,
        near.matches.as_ref().map(|m| m.len() as u64)
    );
}

#[test]
fn baseline_capture_decodes_factual_delta_classes_without_lifecycle_decisions() {
    let doc = baseline("baseline/out/baseline.v1.json");
    assert!(doc.changed.rule_pack);
    assert!(doc.changed.catalog);
    assert!(doc.changed.content);
    let classes: std::collections::BTreeSet<_> =
        doc.findings.iter().map(|f| f.class.as_str()).collect();
    for class in [
        "introduced",
        "unchanged",
        "evidence_changed",
        "no_longer_observed",
        "excluded_by_rulepack",
        "rule_instance_changed",
        "rule_added",
    ] {
        assert!(classes.contains(class), "{class}");
    }
    let changed = doc
        .findings
        .iter()
        .find(|f| f.class == BaselineClass::EvidenceChanged)
        .unwrap();
    assert!(changed.composition.is_some());
    assert!(changed.finding_id.is_some());
    assert!(changed.previous_finding_id.is_some());
}

#[test]
fn continued_baseline_preserves_declared_continuity_as_data() {
    let doc = baseline("baseline-continued/out/baseline.v1.json");
    assert!(
        doc.rules
            .iter()
            .any(|r| r.status == BaselineRuleStatus::Continued)
    );
    assert!(doc.continuity.iter().any(|c| c.matched));
    let row = doc
        .findings
        .iter()
        .find(|f| f.continuity.as_deref() == Some("dash-rule-split"))
        .unwrap();
    assert_ne!(row.finding_id, row.previous_finding_id);
}

#[test]
fn run_cost_capture_decodes_as_explicitly_noncanonical_run_manifest() {
    let doc = RunCostV1::decode(&read("baseline-costed/out/run-cost.v1.json"))
        .unwrap_or_else(|e| panic!("run-cost: {e}"));
    assert_eq!(doc.format, RUN_COST_FORMAT);
    assert_eq!(doc.schema_version, SCHEMA_VERSION);
    assert!(!doc.canonical);
    assert_eq!(doc.tool.release_id, "boris-content-audit/0.2.0");
    assert!(doc.volume.sources > 0);
    assert!(doc.total.wall_ns > 0);
    assert!(doc.phases.iter().any(|p| p.kind == "rule"));
}

#[test]
fn wrong_format_schema_tool_and_digest_fail_closed() {
    let bytes = mutate("generic/out/findings.v1.json", |v| {
        v["format"] = "wrong".into()
    });
    assert!(matches!(
        FindingsV1::decode(&bytes),
        Err(SourceAuditDecodeError::UnknownFormat { .. })
    ));

    let bytes = mutate("generic/out/findings.v1.json", |v| {
        v["schema_version"] = 2.into()
    });
    assert!(matches!(
        FindingsV1::decode(&bytes),
        Err(SourceAuditDecodeError::UnsupportedSchemaVersion { found: 2, .. })
    ));

    let bytes = mutate("generic/out/findings.v1.json", |v| {
        v["tool"]["release_id"] = "other/0.2.0".into()
    });
    assert!(matches!(
        FindingsV1::decode(&bytes),
        Err(SourceAuditDecodeError::UnknownToolFamily { .. })
    ));

    let bytes = mutate("generic/out/findings.v1.json", |v| {
        v["findings"][0]["finding_id"] = "sha256:zzzz".into();
    });
    assert!(matches!(
        FindingsV1::decode(&bytes),
        Err(SourceAuditDecodeError::Json(_))
    ));
}

#[test]
fn occurrence_count_shape_is_validated() {
    let bytes = mutate("generic/out/findings.v1.json", |v| {
        v["findings"][0]["occurrences_listed"] = 99.into();
    });
    assert!(matches!(
        FindingsV1::decode(&bytes),
        Err(SourceAuditDecodeError::InvalidDocument(..))
    ));
}

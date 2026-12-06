//! Headless ingestion fixture for the generic source-audit contract. All
//! upstream JSON comes from real pinned captures under fixtures/.

use cv_contracts::source_audit::{BaselineClass, BaselineV1, FindingsV1};
use cv_core::id::AccountId;
use cv_core::rules::{AuthorityTier, DedupKey, FindingLifecycle};
use cv_core::store::{SmartFilter, SmartFilterLoad};
use cv_model::modules::audit::{
    AuditModule, AuditPort, MemoryPort, SOURCE_AUDIT_CODE, SOURCE_AUDIT_PACK,
    SourceAuditEnforcement, default_ruleset, merge_source_audit, project_source_audit,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/captures/content-audit")
}

fn findings(rel: &str) -> FindingsV1 {
    FindingsV1::decode(&std::fs::read(root().join(rel)).unwrap()).unwrap()
}

fn baseline(rel: &str) -> BaselineV1 {
    BaselineV1::decode(&std::fs::read(root().join(rel)).unwrap()).unwrap()
}

#[test]
fn headless_fixture_projects_navigation_grouping_and_advisory_enforcement() {
    let doc = findings("populations/out/findings.v1.json");
    let projection = project_source_audit(
        &AccountId("local".into()),
        &doc,
        None,
        SourceAuditEnforcement::AdvisoryOnly,
    );

    assert!(!projection.findings.is_empty());
    assert!(
        projection
            .run_population_key
            .starts_with("source-audit:content:sha256:")
    );
    assert!(
        projection
            .worklists
            .by_pack
            .contains_key("filed-populations-sample")
    );
    assert!(
        projection
            .worklists
            .by_rule
            .contains_key("companion-copies")
    );
    assert!(projection.worklists.by_collection.contains_key("haikus"));
    assert!(
        projection
            .worklists
            .by_logical_population
            .contains_key("haiku-companions:haikus/HAI-0004")
    );
    assert!(
        projection
            .worklists
            .by_participant
            .keys()
            .any(|k| k.starts_with("record:haikus/"))
    );
    assert!(
        projection
            .logical_populations
            .contains_key("haiku-companions:haikus/HAI-0004")
    );

    let population_row = projection
        .findings
        .iter()
        .find(|af| af.finding.evidence.detail.as_ref().unwrap()["subject_kind"] == "population")
        .unwrap();
    let detail = population_row.finding.evidence.detail.as_ref().unwrap();
    let occurrences = detail["physical_occurrences"].as_array().unwrap();
    assert_eq!(occurrences.len(), 2);
    assert!(occurrences.iter().all(|o| {
        o["byte_start"].as_u64().unwrap() < o["byte_end"].as_u64().unwrap()
            && o["line_start"].as_u64().unwrap() >= 1
            && o["column"].as_u64().unwrap() >= 1
            && o["path"].as_str().unwrap().ends_with(".md")
    }));
    assert_eq!(
        detail["enforcement"]["capture_vector_policy"],
        "advisory_only"
    );
    assert_eq!(detail["enforcement"]["blocks_publish"], false);
    assert_eq!(population_row.finding.tier, AuthorityTier::Heuristic);
    assert!(!population_row.blocks_publish());
}

#[test]
fn merge_preserves_owner_lifecycle_and_marks_only_no_longer_observed_fixed() {
    let account = AccountId("local".into());
    let previous = findings("generic/out/findings.v1.json");
    let current = findings("baseline/out/findings.v1.json");
    let delta = baseline("baseline/out/baseline.v1.json");

    let first = project_source_audit(
        &account,
        &previous,
        None,
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let ignored_key = first
        .findings
        .iter()
        .find(|af| {
            af.finding.evidence.detail.as_ref().unwrap()["upstream"]["rule_id"]
                == "aphorism-generic-endings"
        })
        .unwrap()
        .finding
        .key
        .clone();
    let mut m = AuditModule::new(
        Box::new(MemoryPort {
            files: Default::default(),
            records: vec![(ignored_key.clone(), FindingLifecycle::Ignored)],
            filters: Vec::new(),
        }),
        default_ruleset(),
    );

    merge_source_audit(&mut m, &first);
    assert!(m.entries().iter().all(|e| e.af.pack == SOURCE_AUDIT_PACK));
    assert!(
        m.entries()
            .iter()
            .any(|e| e.state == FindingLifecycle::Ignored)
    );

    let second = project_source_audit(
        &account,
        &current,
        Some(&delta),
        SourceAuditEnforcement::AdvisoryOnly,
    );
    assert!(
        second
            .worklists
            .by_delta_class
            .contains_key("evidence_changed")
    );
    let refresh = merge_source_audit(&mut m, &second);

    assert_eq!(
        refresh.fixed, 1,
        "only the explicit no_longer_observed row becomes fixed"
    );
    let fixed: Vec<_> = m
        .entries()
        .iter()
        .filter(|e| e.state == FindingLifecycle::Fixed)
        .collect();
    assert_eq!(fixed.len(), 1);
    let fixed_digest =
        fixed[0].af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"]
            .as_str()
            .unwrap()
            .to_string();
    assert!(delta.findings.iter().any(|row| {
        row.class == BaselineClass::NoLongerObserved
            && row.previous_finding_id.as_ref().map(|d| d.as_str()) == Some(fixed_digest.as_str())
    }));

    // A persisted snooze survives re-emission because identity is upstream's
    // stable finding_id digest, not a byte/line span.
    let ignored_id = cv_model::modules::audit::key_id(&ignored_key);
    let ignored_entry = m.entries().iter().find(|e| e.id == ignored_id).unwrap();
    assert_eq!(ignored_entry.state, FindingLifecycle::Ignored);
    assert_eq!(ignored_entry.af.finding.code, SOURCE_AUDIT_CODE);
    assert_eq!(
        ignored_entry.af.finding.evidence.detail.as_ref().unwrap()["upstream"]["rule_id"],
        "aphorism-endings"
    );

    // Rule-pack exclusions and rule-instance changes are configuration facts,
    // not proof of resolution; their rows are not silently marked fixed.
    let open_or_owned = m
        .entries()
        .iter()
        .filter(|e| e.state != FindingLifecycle::Fixed)
        .count();
    assert!(open_or_owned > current.findings.len());
}

#[test]
fn reobserved_fixed_finding_restores_its_owner_lifecycle() {
    let account = AccountId("local".into());
    let previous = findings("generic/out/findings.v1.json");
    let current = findings("baseline/out/findings.v1.json");
    let delta = baseline("baseline/out/baseline.v1.json");
    let first = project_source_audit(
        &account,
        &previous,
        None,
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let fixed_digest = delta
        .findings
        .iter()
        .find(|row| row.class == BaselineClass::NoLongerObserved)
        .unwrap()
        .previous_finding_id
        .as_ref()
        .unwrap()
        .as_str();
    let owner_key = first
        .findings
        .iter()
        .find(|af| {
            af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"] == fixed_digest
        })
        .unwrap()
        .finding
        .key
        .clone();
    let owner_id = cv_model::modules::audit::key_id(&owner_key);
    let mut m = AuditModule::new(
        Box::new(MemoryPort {
            files: Default::default(),
            records: vec![(owner_key, FindingLifecycle::Ignored)],
            filters: Vec::new(),
        }),
        default_ruleset(),
    );
    merge_source_audit(&mut m, &first);
    let second = project_source_audit(
        &account,
        &current,
        Some(&delta),
        SourceAuditEnforcement::AdvisoryOnly,
    );
    merge_source_audit(&mut m, &second);
    let state = |m: &AuditModule| m.entries().iter().find(|e| e.id == owner_id).unwrap().state;
    assert_eq!(state(&m), FindingLifecycle::Fixed);

    merge_source_audit(&mut m, &first);

    assert_eq!(state(&m), FindingLifecycle::Ignored);
}

#[test]
fn declared_continuity_transfers_owner_lifecycle_across_rule_and_finding_id_changes() {
    let account = AccountId("local".into());
    let previous = findings("generic/out/findings.v1.json");
    let current = findings("baseline-continued/out/findings.v1.json");
    let delta = baseline("baseline-continued/out/baseline.v1.json");
    let previous_projection = project_source_audit(
        &account,
        &previous,
        None,
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let continued = delta
        .findings
        .iter()
        .find(|row| {
            row.continuity.as_deref() == Some("dash-rule-split") && row.finding_id.is_some()
        })
        .unwrap();
    let previous_digest = continued.previous_finding_id.as_ref().unwrap().as_str();
    let previous_row = previous_projection
        .findings
        .iter()
        .find(|af| {
            af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"]
                == previous_digest
        })
        .unwrap();
    let previous_key = previous_row.finding.key.clone();
    let mut m = AuditModule::new(
        Box::new(MemoryPort {
            files: Default::default(),
            records: vec![(previous_key, FindingLifecycle::Ignored)],
            filters: Vec::new(),
        }),
        default_ruleset(),
    );
    merge_source_audit(&mut m, &previous_projection);

    let current_projection = project_source_audit(
        &account,
        &current,
        Some(&delta),
        SourceAuditEnforcement::AdvisoryOnly,
    );
    merge_source_audit(&mut m, &current_projection);

    let current_digest = continued.finding_id.as_ref().unwrap().as_str();
    let transferred: Vec<_> = m
        .entries()
        .iter()
        .filter(|e| {
            e.af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"]
                == current_digest
        })
        .collect();
    assert_eq!(transferred.len(), 1);
    assert_eq!(transferred[0].state, FindingLifecycle::Ignored);
    assert_eq!(transferred[0].af.finding.code, SOURCE_AUDIT_CODE);
    assert!(
        !m.entries().iter().any(|e| {
            e.af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"]
                == previous_digest
        }),
        "the continuity predecessor row is replaced rather than duplicated"
    );

    // The same transfer works from the persisted lifecycle sidecar alone,
    // which is the restart path: no previous in-memory rows exist yet.
    let mut restarted = AuditModule::new(
        Box::new(MemoryPort {
            files: Default::default(),
            records: vec![(previous_row.finding.key.clone(), FindingLifecycle::Ignored)],
            filters: Vec::new(),
        }),
        default_ruleset(),
    );
    merge_source_audit(&mut restarted, &current_projection);
    assert!(restarted.entries().iter().any(|e| {
        e.state == FindingLifecycle::Ignored
            && e.af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"]
                == current_digest
    }));
}

#[derive(Clone, Default)]
struct SharedMemoryPort(Arc<Mutex<MemoryPort>>);

impl AuditPort for SharedMemoryPort {
    fn read(&self, root: &str, rel: &str) -> Result<Vec<u8>, String> {
        self.0.lock().unwrap().read(root, rel)
    }
    fn lifecycle(&mut self) -> Result<Vec<(DedupKey, FindingLifecycle)>, String> {
        self.0.lock().unwrap().lifecycle()
    }
    fn record(&mut self, key: &DedupKey, to: FindingLifecycle) -> Result<(), String> {
        self.0.lock().unwrap().record(key, to)
    }
    fn filters(&mut self) -> Result<SmartFilterLoad, String> {
        self.0.lock().unwrap().filters()
    }
    fn save_filter(&mut self, filter: &SmartFilter) -> Result<(), String> {
        self.0.lock().unwrap().save_filter(filter)
    }
    fn delete_filter(&mut self, id: &cv_core::id::StableId) -> Result<(), String> {
        self.0.lock().unwrap().delete_filter(id)
    }
    fn describe(&self) -> String {
        "shared memory".into()
    }
}

fn continued_fixture_keys(
    account: &AccountId,
) -> (
    cv_rules::AuditFinding,
    cv_rules::AuditFinding,
    cv_contracts::source_audit::BaselineV1,
    cv_model::modules::audit::SourceAuditProjection,
    cv_model::modules::audit::SourceAuditProjection,
) {
    let previous = findings("generic/out/findings.v1.json");
    let current = findings("baseline-continued/out/findings.v1.json");
    let delta = baseline("baseline-continued/out/baseline.v1.json");
    let previous_projection = project_source_audit(
        account,
        &previous,
        None,
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let continued = delta
        .findings
        .iter()
        .find(|row| {
            row.continuity.as_deref() == Some("dash-rule-split") && row.finding_id.is_some()
        })
        .unwrap();
    let previous_digest = continued.previous_finding_id.as_ref().unwrap().as_str();
    let current_digest = continued.finding_id.as_ref().unwrap().as_str();
    let previous_row = previous_projection
        .findings
        .iter()
        .find(|af| {
            af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"]
                == previous_digest
        })
        .unwrap()
        .clone();
    let current_projection = project_source_audit(
        account,
        &current,
        Some(&delta),
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let current_row = current_projection
        .findings
        .iter()
        .find(|af| {
            af.finding.evidence.detail.as_ref().unwrap()["upstream"]["finding_id"] == current_digest
        })
        .unwrap()
        .clone();
    let aged_projection = project_source_audit(
        account,
        &current,
        None,
        SourceAuditEnforcement::AdvisoryOnly,
    );
    (
        previous_row,
        current_row,
        delta,
        previous_projection,
        aged_projection,
    )
}

#[test]
fn exact_override_wins_over_declared_continuity_on_a_cold_restart() {
    let account = AccountId("local".into());
    let (previous_row, current_row, delta, _previous_projection, _aged) =
        continued_fixture_keys(&account);
    let current = findings("baseline-continued/out/findings.v1.json");
    let current_projection = project_source_audit(
        &account,
        &current,
        Some(&delta),
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let mut restarted = AuditModule::new(
        Box::new(MemoryPort {
            files: Default::default(),
            records: vec![
                (previous_row.finding.key, FindingLifecycle::Ignored),
                (current_row.finding.key.clone(), FindingLifecycle::Wontfix),
            ],
            filters: Vec::new(),
        }),
        default_ruleset(),
    );

    merge_source_audit(&mut restarted, &current_projection);

    let current_id = cv_model::modules::audit::key_id(&current_row.finding.key);
    let entry = restarted
        .entries()
        .iter()
        .find(|e| e.id == current_id)
        .unwrap();
    assert_eq!(entry.state, FindingLifecycle::Wontfix);
}

#[test]
fn exact_reopen_wins_over_continuity_and_is_not_overwritten_on_a_cold_restart() {
    let account = AccountId("local".into());
    let (previous_row, current_row, delta, _previous_projection, _aged) =
        continued_fixture_keys(&account);
    let current = findings("baseline-continued/out/findings.v1.json");
    let current_projection = project_source_audit(
        &account,
        &current,
        Some(&delta),
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let port = SharedMemoryPort(Arc::new(Mutex::new(MemoryPort {
        files: Default::default(),
        records: vec![
            (previous_row.finding.key, FindingLifecycle::Ignored),
            (current_row.finding.key.clone(), FindingLifecycle::Open),
        ],
        filters: Vec::new(),
    })));
    let shared = port.clone();
    let mut restarted = AuditModule::new(Box::new(port), default_ruleset());

    merge_source_audit(&mut restarted, &current_projection);

    let current_id = cv_model::modules::audit::key_id(&current_row.finding.key);
    let entry = restarted
        .entries()
        .iter()
        .find(|e| e.id == current_id)
        .unwrap();
    assert_eq!(entry.state, FindingLifecycle::Open);
    let persisted = shared.0.lock().unwrap().records.clone();
    assert!(
        !persisted
            .iter()
            .any(|(key, state)| *key == current_row.finding.key
                && *state == FindingLifecycle::Ignored),
        "continuity must not auto-persist over the exact reopen: {persisted:?}"
    );
}

#[test]
fn continuity_transferred_owner_lifecycle_is_persisted_after_the_edge_ages_out() {
    let account = AccountId("local".into());
    let (previous_row, current_row, delta, previous_projection, aged_projection) =
        continued_fixture_keys(&account);
    let current = findings("baseline-continued/out/findings.v1.json");
    let current_projection = project_source_audit(
        &account,
        &current,
        Some(&delta),
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let port = SharedMemoryPort(Arc::new(Mutex::new(MemoryPort {
        files: Default::default(),
        records: vec![(previous_row.finding.key, FindingLifecycle::Ignored)],
        filters: Vec::new(),
    })));
    let shared = port.clone();
    let mut first_run = AuditModule::new(Box::new(port), default_ruleset());
    merge_source_audit(&mut first_run, &previous_projection);
    merge_source_audit(&mut first_run, &current_projection);

    let persisted = shared.0.lock().unwrap().records.clone();
    assert!(
        persisted
            .iter()
            .any(|(key, state)| *key == current_row.finding.key
                && *state == FindingLifecycle::Ignored),
        "continuity transfer must write the successor key: {persisted:?}"
    );

    let mut restarted = AuditModule::new(
        Box::new(MemoryPort {
            files: Default::default(),
            records: persisted,
            filters: Vec::new(),
        }),
        default_ruleset(),
    );
    merge_source_audit(&mut restarted, &aged_projection);

    let current_id = cv_model::modules::audit::key_id(&current_row.finding.key);
    let entry = restarted
        .entries()
        .iter()
        .find(|e| e.id == current_id)
        .unwrap();
    assert_eq!(entry.state, FindingLifecycle::Ignored);
}

#[test]
fn blocking_intent_never_becomes_publication_blocking_without_workspace_policy() {
    let doc = findings("generic/out/findings.v1.json");
    let projection = project_source_audit(
        &AccountId("local".into()),
        &doc,
        None,
        SourceAuditEnforcement::AdvisoryOnly,
    );
    let blocking_intent = projection
        .findings
        .iter()
        .filter(|af| af.finding.evidence.detail.as_ref().unwrap()["blocking_intent"] == true)
        .count();
    assert!(blocking_intent > 0);
    assert!(
        projection
            .findings
            .iter()
            .all(|af| !af.blocks_publish() && af.finding.tier == AuthorityTier::Heuristic)
    );
}

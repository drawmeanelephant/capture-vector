//! Headless ingestion and lifecycle projection for generic source-audit
//! artifacts. Capture Vector owns lifecycle; upstream supplies observations,
//! exact navigation, and factual deltas only.

use super::{AuditModule, Entry, Refresh, key_id, sort_entries};
use cv_contracts::source_audit::{
    BaselineClass, BaselineFinding, BaselineV1, FindingsV1, LogicalPopulation, SourceAuditSeverity,
};
use cv_core::id::{AccountId, NounId, NounKind, StableId, noun_kind};
use cv_core::rules::{
    AuthorityTier, CheckStatus, DedupKey, Evidence, Finding, FindingLifecycle, Severity,
};
use cv_core::sys::Hash;
use cv_rules::AuditFinding;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

pub const SOURCE_AUDIT_PACK: &str = "boris-content-audit-source";
pub const SOURCE_AUDIT_CODE: &str = "boris-content-audit-source-finding";

/// Capture Vector's only source-editorial enforcement posture today. A
/// repository `blocking_intent` bit is preserved as data, but publication
/// blocking requires a future explicit Capture Vector/workspace policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceAuditEnforcement {
    AdvisoryOnly,
}

impl SourceAuditEnforcement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AdvisoryOnly => "advisory_only",
        }
    }
}

/// Lifecycle meaning Capture Vector may infer from one upstream delta class.
/// `NoInference` is deliberate: rule-pack/editorial configuration changes do
/// not prove a source problem was fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LifecycleEvidence {
    OpenEvidence,
    FixedEvidence,
    NoInference,
}

/// Lifecycle evidence for one baseline row, using both its class and whether
/// it links a current finding. A rule-added or rule-instance-changed row with
/// a current finding is still an observation; the same class for a
/// previous-only row is not proof that the source problem was fixed.
pub fn lifecycle_evidence_for_row(row: &BaselineFinding) -> LifecycleEvidence {
    if row.finding_id.is_some()
        && matches!(
            row.class,
            BaselineClass::Introduced
                | BaselineClass::Unchanged
                | BaselineClass::EvidenceChanged
                | BaselineClass::RuleAdded
                | BaselineClass::RuleInstanceChanged
        )
    {
        return LifecycleEvidence::OpenEvidence;
    }
    lifecycle_evidence(&row.class)
}

pub fn lifecycle_evidence(class: &BaselineClass) -> LifecycleEvidence {
    match class {
        BaselineClass::Introduced | BaselineClass::Unchanged | BaselineClass::EvidenceChanged => {
            LifecycleEvidence::OpenEvidence
        }
        BaselineClass::NoLongerObserved => LifecycleEvidence::FixedEvidence,
        BaselineClass::ExcludedByRulepack
        | BaselineClass::RuleInstanceChanged
        | BaselineClass::RuleAdded
        | BaselineClass::BeyondFindingCap
        | BaselineClass::Unknown(_) => LifecycleEvidence::NoInference,
    }
}

/// Grouping indexes for the source-audit worklists. Values are Capture Vector
/// finding row keys, sorted for deterministic replay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAuditWorklists {
    pub by_rule: BTreeMap<String, BTreeSet<String>>,
    pub by_pack: BTreeMap<String, BTreeSet<String>>,
    pub by_collection: BTreeMap<String, BTreeSet<String>>,
    pub by_logical_population: BTreeMap<String, BTreeSet<String>>,
    pub by_participant: BTreeMap<String, BTreeSet<String>>,
    pub by_delta_class: BTreeMap<String, BTreeSet<String>>,
}

/// Logical-population evidence kept separate from physical occurrences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogicalPopulationEntry {
    pub population: LogicalPopulation,
    pub finding_keys: BTreeSet<String>,
}

/// One typed generic-mode handoff from the composition root. The artifacts
/// are already decoded at the contract boundary; no upstream semantics are
/// recomputed here.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceAuditCompleteRun {
    pub run_id: String,
    pub findings: cv_contracts::source_audit::FindingsV1,
    pub baseline: Option<cv_contracts::source_audit::BaselineV1>,
    /// Workspace-relative findings artifact location, when known.
    pub evidence_path: Option<String>,
    /// Workspace-relative baseline artifact location, when one was produced.
    pub baseline_path: Option<String>,
    /// Opaque stable identity of the audited content input, supplied by the
    /// composition root. It is not a filesystem path.
    pub content_input_identity: Option<String>,
    pub previous_run_id: Option<String>,
    pub previous_findings_path: Option<String>,
}

/// Pure headless projection of one findings document plus an optional factual
/// baseline. `run_population_key` is Capture Vector's staleness/population key;
/// it is not the same concept as upstream logical populations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceAuditProjection {
    pub run_population_key: String,
    pub findings: Vec<AuditFinding>,
    pub worklists: SourceAuditWorklists,
    pub logical_populations: BTreeMap<String, LogicalPopulationEntry>,
    pub lifecycle: BTreeMap<String, LifecycleEvidence>,
}

fn severity(severity: &SourceAuditSeverity) -> Severity {
    match severity {
        SourceAuditSeverity::Error => Severity::Error,
        SourceAuditSeverity::Warning => Severity::Warning,
        SourceAuditSeverity::Info | SourceAuditSeverity::Unknown(_) => Severity::Info,
    }
}

fn digest_hash(digest: &cv_contracts::source_audit::Sha256Digest) -> Hash {
    Hash::from_hex(digest.as_str().strip_prefix("sha256:").unwrap())
        .expect("contract boundary validated sha256 digest")
}

fn digest_key(digest: &cv_contracts::source_audit::Sha256Digest) -> String {
    digest.as_str().strip_prefix("sha256:").unwrap().to_string()
}

fn finding_subject(account: &AccountId, finding_id: &str) -> NounId {
    NounId {
        account: account.clone(),
        kind: NounKind::register(noun_kind::ARTIFACT),
        stable: StableId(format!("source-audit-finding:{finding_id}")),
    }
}

fn participant_key(path: &str, record_id: Option<&str>) -> String {
    match record_id {
        Some(record) => format!("record:{record}"),
        None => format!("path:{path}"),
    }
}

/// Project upstream facts into Capture Vector rows and grouping indexes.
/// No matching or editorial semantics are recomputed here.
pub fn project_source_audit(
    account: &AccountId,
    findings: &FindingsV1,
    baseline: Option<&BaselineV1>,
    enforcement: SourceAuditEnforcement,
) -> SourceAuditProjection {
    let mut by_delta_fact = BTreeMap::new();
    let mut lifecycle = BTreeMap::new();
    if let Some(baseline) = baseline {
        for row in &baseline.findings {
            let effect = lifecycle_evidence_for_row(row);
            if let Some(id) = &row.finding_id {
                by_delta_fact.insert(digest_key(id), row);
                lifecycle.insert(digest_key(id), effect);
            }
            if let Some(id) = &row.previous_finding_id {
                lifecycle.insert(digest_key(id), effect);
            }
        }
    }

    let run_population_key = format!(
        "source-audit:{}:{}",
        findings.source.content_root, findings.inputs.corpus_digest
    );
    let mut projected = Vec::with_capacity(findings.findings.len());
    let mut worklists = SourceAuditWorklists::default();
    let mut logical_populations = BTreeMap::new();

    for finding in &findings.findings {
        let finding_hex = digest_key(&finding.finding_id);
        let subject = finding_subject(account, &finding_hex);
        let target_hash = digest_hash(&finding.finding_id);
        // Upstream rule ids, modules, and even finding ids can change across
        // declared continuity. The discriminator that survives ordinary
        // evidence movement is upstream finding_id; keep the audit code constant
        // so rule/pack renames cannot by themselves orphan owner lifecycle.
        let key = DedupKey {
            code: SOURCE_AUDIT_CODE.to_string(),
            subject: subject.clone(),
            target_hash,
        };
        let row_key = key_id(&key);
        let delta = by_delta_fact.get(&finding_hex);
        let occurrences =
            serde_json::to_value(&finding.occurrences).expect("source-audit occurrences serialize");
        let upstream = serde_json::to_value(finding).expect("source-audit finding serializes");
        let detail = json!({
            "contract": "boris-content-audit-findings",
            "schema_version": findings.schema_version,
            "findings_revision": findings.provenance.as_ref().map(|p| p.engine.findings_revision),
            "run_population_key": run_population_key,
            "rule": {
                "id": finding.rule_id,
                "module": finding.module,
                "module_version": finding.module_version,
                "instance_digest": finding.rule_instance_digest,
                "pack_id": findings.rule_pack.pack_id,
                "pack_version": findings.rule_pack.pack_version,
                "pack_schema_version": findings.rule_pack.schema_version,
                "pack_digest": findings.rule_pack.digest,
            },
            "subject_kind": finding.subject.kind.as_str(),
            "measurements": finding.measurements,
            "blocking_intent": finding.blocking_intent,
            "enforcement": {
                "repository_blocking_intent": finding.blocking_intent,
                "capture_vector_policy": enforcement.as_str(),
                "workspace_policy": null,
                "blocks_publish": false,
                "reason": "no explicit Capture Vector/workspace source-editorial enforcement policy is configured"
            },
            "physical_occurrences": occurrences,
            "logical_population_memberships": finding.occurrences.iter().map(|o| &o.memberships).collect::<Vec<_>>(),
            "exception": finding.exception,
            "evidence_digest": finding.evidence_digest,
            "delta": delta.map(|row| json!({
                "class": row.class.as_str(),
                "lifecycle_evidence": lifecycle_evidence_for_row(row),
                "previous_finding_id": row.previous_finding_id,
                "previous_evidence_digest": row.previous_evidence_digest,
                "continuity": row.continuity,
                "composition": row.composition,
            })),
            "upstream": upstream,
        });
        let af = AuditFinding {
            pack: SOURCE_AUDIT_PACK.into(),
            finding: Finding {
                code: SOURCE_AUDIT_CODE.to_string(),
                tier: AuthorityTier::Heuristic,
                severity: severity(&finding.severity),
                status: CheckStatus::Failed,
                subject,
                key,
                evidence: Evidence {
                    summary: format!(
                        "{}: {} occurrence(s) of {} evidence. Capture Vector treats repository blocking_intent as advisory data unless explicit workspace enforcement is configured.",
                        finding.rule_id,
                        finding.occurrence_count,
                        finding.subject.kind.as_str()
                    ),
                    detail: Some(detail),
                },
                fix: None,
                lifecycle: FindingLifecycle::Open,
            },
        };

        worklists
            .by_rule
            .entry(finding.rule_id.clone())
            .or_default()
            .insert(row_key.clone());
        worklists
            .by_pack
            .entry(findings.rule_pack.pack_id.clone())
            .or_default()
            .insert(row_key.clone());
        if let Some(row) = delta {
            worklists
                .by_delta_class
                .entry(row.class.as_str().to_string())
                .or_default()
                .insert(row_key.clone());
        }
        for occurrence in &finding.occurrences {
            worklists
                .by_collection
                .entry(occurrence.location.collection.clone())
                .or_default()
                .insert(row_key.clone());
            worklists
                .by_participant
                .entry(participant_key(
                    &occurrence.location.path,
                    occurrence.location.record_id.as_deref(),
                ))
                .or_default()
                .insert(row_key.clone());
            for membership in &occurrence.memberships {
                worklists
                    .by_logical_population
                    .entry(membership.population_id.clone())
                    .or_default()
                    .insert(row_key.clone());
            }
        }
        if let Some(population) = &finding.population {
            worklists
                .by_logical_population
                .entry(population.population_id.clone())
                .or_default()
                .insert(row_key.clone());
        }
        projected.push(af);
    }

    if let Some(populations) = &findings.populations {
        for population in &populations.list {
            let finding_keys = worklists
                .by_logical_population
                .get(&population.population_id)
                .cloned()
                .unwrap_or_default();
            logical_populations.insert(
                population.population_id.clone(),
                LogicalPopulationEntry {
                    population: population.clone(),
                    finding_keys,
                },
            );
        }
    }

    SourceAuditProjection {
        run_population_key,
        findings: projected,
        worklists,
        logical_populations,
        lifecycle,
    }
}

fn key_for_finding_digest(account: &AccountId, digest: &str) -> Option<DedupKey> {
    let hex = digest.strip_prefix("sha256:")?;
    Some(DedupKey {
        code: SOURCE_AUDIT_CODE.to_string(),
        subject: finding_subject(account, hex),
        target_hash: Hash::from_hex(hex).ok()?,
    })
}

fn upstream_finding_id(entry: &Entry) -> Option<&str> {
    entry
        .af
        .finding
        .evidence
        .detail
        .as_ref()?
        .get("upstream")?
        .get("finding_id")?
        .as_str()
}

/// Merge projected rows into the audit mailbox. Rows absent because upstream
/// says `no_longer_observed` become Capture Vector `fixed`; rows absent for
/// rule-pack/configuration reasons retain their owner-controlled state rather
/// than letting the auditor decide workflow.
pub fn merge_source_audit(module: &mut AuditModule, projection: &SourceAuditProjection) -> Refresh {
    let (mut prev, mut next): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut module.entries)
        .into_iter()
        .partition(|e| e.af.pack == SOURCE_AUDIT_PACK);
    let mut refresh = Refresh::default();
    let mut current_ids = BTreeSet::new();

    for af in projection.findings.clone() {
        let id = key_id(&af.finding.key);
        current_ids.insert(id.clone());
        let continuity_previous = af.finding.evidence.detail.as_ref().and_then(|detail| {
            let delta = detail.get("delta")?;
            delta.get("continuity")?.as_str()?;
            delta.get("previous_finding_id")?.as_str()
        });
        let exact_position = prev.iter().position(|e| e.id == id);
        let predecessor_position = if exact_position.is_none() {
            continuity_previous.and_then(|previous| {
                prev.iter()
                    .position(|e| upstream_finding_id(e) == Some(previous))
            })
        } else {
            None
        };
        let continuity_override = continuity_previous.and_then(|previous| {
            let predecessor = key_for_finding_digest(&af.finding.subject.account, previous)?;
            module.overrides.get(&key_id(&predecessor)).copied()
        });
        let exact_override = module.overrides.get(&id).copied();
        let prior_position = exact_position.or(predecessor_position);
        let state = match prior_position {
            Some(i) if prev[i].state != FindingLifecycle::Fixed => {
                let carried = prev.remove(i).state;
                exact_override.unwrap_or(carried)
            }
            Some(i) => {
                prev.remove(i);
                exact_override
                    .or(continuity_override)
                    .unwrap_or(FindingLifecycle::Open)
            }
            None => exact_override
                .or(continuity_override)
                .unwrap_or(FindingLifecycle::Open),
        };
        if exact_override.is_none()
            && matches!(state, FindingLifecycle::Ignored | FindingLifecycle::Wontfix)
        {
            module.overrides.insert(id.clone(), state);
            match module.port.record(&af.finding.key, state) {
                Ok(()) => module.store_error = None,
                Err(err) => module.store_error = Some(err),
            }
        }
        if prior_position.is_some() {
            refresh.carried += 1;
        } else {
            refresh.opened += 1;
        }
        next.push(Entry::new(id, af, state));
    }

    for mut entry in prev {
        let fixed_evidence = upstream_finding_id(&entry).and_then(|digest| {
            let hex = digest.strip_prefix("sha256:")?;
            projection.lifecycle.get(hex)
        }) == Some(&LifecycleEvidence::FixedEvidence);
        if fixed_evidence {
            if entry.state != FindingLifecycle::Fixed {
                refresh.fixed += 1;
            }
            entry.state = FindingLifecycle::Fixed;
        } else {
            refresh.carried += 1;
        }
        if !current_ids.contains(&entry.id) {
            next.push(entry);
        }
    }

    sort_entries(&mut next);
    module.entries = next;
    module.refresh = Some(refresh);
    module.reindex();
    refresh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_classes_map_conservatively_to_capture_vector_lifecycle_evidence() {
        assert_eq!(
            lifecycle_evidence(&BaselineClass::NoLongerObserved),
            LifecycleEvidence::FixedEvidence
        );
        assert_eq!(
            lifecycle_evidence(&BaselineClass::EvidenceChanged),
            LifecycleEvidence::OpenEvidence
        );
        for class in [
            BaselineClass::ExcludedByRulepack,
            BaselineClass::RuleInstanceChanged,
            BaselineClass::RuleAdded,
            BaselineClass::BeyondFindingCap,
        ] {
            assert_eq!(lifecycle_evidence(&class), LifecycleEvidence::NoInference);
        }
    }
}

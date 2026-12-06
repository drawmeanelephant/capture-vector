use cv_contracts::content_audit::{
    AlignmentStatus, CoverageState, DeltaKind, ExceptionSeverity, ReportV2,
};
use cv_core::id::{AccountId, NounId, NounKind, StableId, noun_kind};
use cv_core::rules::{AuthorityTier, CheckStatus, DedupKey, FindingLifecycle, Severity};
use cv_core::sys::Hash;
use cv_rules::AuditFinding;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const CONTENT_AUDIT_PACK: &str = "boris-content-audit";
pub(crate) const EMPTY_POPULATION_CODE: &str = "content_audit_empty_population";
pub const CONTENT_AUDIT_AUTHORITY: &str = "boris-content-audit advisory evidence only; Boris validate/check remains the publication authority; this row never blocks preflight or publish";

const REPORT_SUBJECT: &str = "boris-content-audit:report";
const UNATTRIBUTED_SUBJECT: &str = "boris-content-audit:unattributed";

#[derive(Debug, Clone, PartialEq)]
pub enum ContentAuditEvidence {
    Complete(Box<ContentAuditCompleteRun>),
    GenericComplete(Box<super::SourceAuditCompleteRun>),
    Failed(ContentAuditFailedRun),
}

impl ContentAuditEvidence {
    pub fn complete(run: ContentAuditCompleteRun) -> Self {
        Self::Complete(Box::new(run))
    }

    pub fn failed(run_id: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Failed(ContentAuditFailedRun {
            run_id: run_id.into(),
            reason: reason.into(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContentAuditCompleteRun {
    pub run_id: String,
    pub report: ReportV2,
    /// Workspace-relative report or evidence-directory location, when the
    /// composition root knows one.
    pub evidence_path: Option<String>,
    /// Opaque stable identity of the audited content input, supplied by the
    /// composition root. It is not a filesystem path.
    pub content_input_identity: Option<String>,
    pub staleness: ContentAuditStaleness,
    pub delta_basis: ContentAuditDeltaBasis,
}

impl ContentAuditCompleteRun {
    pub fn new(run_id: impl Into<String>, report: ReportV2) -> Self {
        Self {
            run_id: run_id.into(),
            report,
            evidence_path: None,
            content_input_identity: None,
            staleness: ContentAuditStaleness::Unknown,
            delta_basis: ContentAuditDeltaBasis::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentAuditStaleness {
    Current,
    Stale { reason: String },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContentAuditDeltaBasis {
    pub previous_run_id: Option<String>,
    pub previous_report_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentAuditFailedRun {
    pub run_id: String,
    pub reason: String,
}

pub(crate) struct ContentAuditProjection {
    pub population_key: String,
    pub zero_population: bool,
    pub findings: Vec<AuditFinding>,
}

#[derive(Debug, Clone)]
struct PopulationKey {
    key: String,
    mode: String,
    page_family: String,
    source_root_label: String,
    policy_digest: String,
    scope_type: String,
    scope_totals: String,
    scope_collections: Option<Vec<String>>,
    collection_filter: Vec<String>,
    content_input_identity: Option<String>,
}

impl PopulationKey {
    fn new(report: &ReportV2, content_input_identity: Option<&str>) -> Self {
        let scope_collections = report.scope.collections.as_ref().map(|v| sorted_unique(v));
        let collection_filter = sorted_unique(&report.collection_filter);
        let content_input_identity = content_input_identity.map(str::to_string);
        let key = serde_json::to_string(&(
            report.mode.as_str(),
            report.page_family.as_str(),
            report.policy_digest.as_str(),
            report.scope.type_name.as_str(),
            report.scope.totals.as_str(),
            &scope_collections,
            &collection_filter,
            &content_input_identity,
        ))
        .expect("population key serialization cannot fail");
        Self {
            key,
            mode: report.mode.as_str().into(),
            page_family: report.page_family.as_str().into(),
            source_root_label: report.source_root_label.clone(),
            policy_digest: report.policy_digest.clone(),
            scope_type: report.scope.type_name.as_str().into(),
            scope_totals: report.scope.totals.as_str().into(),
            scope_collections,
            collection_filter,
            content_input_identity,
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "key": self.key,
            "mode": self.mode,
            "page_family": self.page_family,
            "source_root_label": self.source_root_label,
            "policy_digest": self.policy_digest,
            "scope_type": self.scope_type,
            "scope_totals": self.scope_totals,
            "scope_collections": self.scope_collections,
            "collection_filter": self.collection_filter,
            "content_input_identity": self.content_input_identity,
        })
    }
}

fn sorted_unique(values: &[String]) -> Vec<String> {
    values
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attribution {
    Canonical,
    Unattributed,
    ReportScope,
}

impl Attribution {
    fn as_str(self) -> &'static str {
        match self {
            Self::Canonical => "canonical",
            Self::Unattributed => "unattributed",
            Self::ReportScope => "report_scope",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Canonical => {
                "subject is a canonical content-record id from the report; page click-through requires exactly one current explicit Boris PageRecord id match"
            }
            Self::Unattributed => {
                "upstream subject cannot be connected to a canonical content-record id; no page link is inferred from a path"
            }
            Self::ReportScope => "report/population-scope evidence; no page link",
        }
    }
}

struct Projector<'a> {
    run: &'a ContentAuditCompleteRun,
    report: &'a ReportV2,
    canonical_ids: BTreeSet<&'a str>,
    population: PopulationKey,
}

impl<'a> Projector<'a> {
    fn new(run: &'a ContentAuditCompleteRun) -> Self {
        let report = &run.report;
        let canonical_ids = report
            .records
            .iter()
            .filter_map(|r| r.id.as_deref())
            .collect();
        let population = PopulationKey::new(report, run.content_input_identity.as_deref());
        Self {
            run,
            report,
            canonical_ids,
            population,
        }
    }

    fn rows(&self) -> Vec<AuditFinding> {
        let mut rows = Vec::new();
        rows.extend(self.exception_rows());
        rows.extend(self.malformed_unit_rows());
        rows.extend(self.missing_coverage_rows());
        rows.extend(self.coverage_rows());
        rows.extend(self.alignment_rows());
        if self.report.coverage_overall.expected == 0 {
            rows.push(self.empty_population_row());
        }
        dedup_rows(rows)
    }

    fn page_subject(&self, id: &str) -> NounId {
        NounId {
            account: AccountId("local".into()),
            kind: NounKind::register(noun_kind::PAGE),
            stable: StableId(id.into()),
        }
    }

    fn artifact_subject(&self, stable: &str) -> NounId {
        NounId {
            account: AccountId("local".into()),
            kind: NounKind::register(noun_kind::ARTIFACT),
            stable: StableId(stable.into()),
        }
    }

    fn subject_for(&self, canonical_id: Option<&str>) -> (NounId, Attribution) {
        match canonical_id {
            Some(id) if self.canonical_ids.contains(id) => {
                (self.page_subject(id), Attribution::Canonical)
            }
            _ => (
                self.artifact_subject(UNATTRIBUTED_SUBJECT),
                Attribution::Unattributed,
            ),
        }
    }

    fn exception_rows(&self) -> Vec<AuditFinding> {
        let mut shape_counts: BTreeMap<ExceptionShape, usize> = BTreeMap::new();
        for exception in &self.report.exceptions {
            *shape_counts.entry(exception_shape(exception)).or_default() += 1;
        }
        self.report
            .exceptions
            .iter()
            .map(|exception| {
                let shape = exception_shape(exception);
                let include_detail = shape_counts.get(&shape).copied().unwrap_or(0) > 1;
                let participants = shape.2;
                let fingerprint = serde_json::json!([
                    "exception",
                    exception.rule_id.as_str(),
                    exception.subject,
                    participants,
                    include_detail.then_some(exception.detail.as_str()),
                ]);
                let (subject, attribution) = self.subject_for(Some(exception.subject.as_str()));
                let severity = match exception.severity {
                    ExceptionSeverity::Structural => Severity::Error,
                    ExceptionSeverity::Finding => Severity::Warning,
                    ExceptionSeverity::Info => Severity::Info,
                    ExceptionSeverity::Unknown(_) => Severity::Warning,
                };
                let mut delta_ids = vec![exception.subject.as_str()];
                delta_ids.extend(
                    exception
                        .participants
                        .iter()
                        .map(|participant| participant.id.as_str()),
                );
                self.finding(RowSpec {
                    code: format!("content_audit_exception_{}", exception.rule_id.as_str()),
                    severity,
                    subject,
                    attribution,
                    fingerprint,
                    summary: format!(
                        "boris-content-audit exception {} on {}: {}. {CONTENT_AUDIT_AUTHORITY}.",
                        exception.rule_id.as_str(),
                        exception.subject,
                        exception.detail
                    ),
                    upstream: serde_json::json!({ "exception": exception }),
                    delta_ids,
                })
            })
            .collect()
    }

    fn malformed_unit_rows(&self) -> Vec<AuditFinding> {
        let mut rows = Vec::new();
        for record in &self.report.records {
            for detail in &record.malformed_unit_details {
                let canonical = record.id.as_deref();
                let fingerprint = serde_json::json!([
                    "malformed_unit",
                    canonical,
                    detail.unit_index,
                    detail.expected_shape.kind.as_str(),
                    detail.expected_shape.lines,
                    detail.observed_shape.kind.as_str(),
                    detail.observed_shape.lines,
                ]);
                let (subject, attribution) = self.subject_for(canonical);
                let name = canonical.unwrap_or(record.source_path.as_str());
                rows.push(self.finding(RowSpec {
                    code: "content_audit_malformed_unit".into(),
                    severity: Severity::Error,
                    subject,
                    attribution,
                    fingerprint,
                    summary: format!(
                        "boris-content-audit found malformed verse unit {} in {}: expected {}/{} line(s), observed {}/{} line(s). {CONTENT_AUDIT_AUTHORITY}.",
                        detail.unit_index,
                        name,
                        detail.expected_shape.kind.as_str(),
                        detail.expected_shape.lines,
                        detail.observed_shape.kind.as_str(),
                        detail.observed_shape.lines
                    ),
                    upstream: serde_json::json!({
                        "record_id": record.id,
                        "collection": record.collection,
                        "malformed_unit": detail,
                    }),
                    delta_ids: canonical.into_iter().collect(),
                }));
            }
        }
        rows
    }

    fn missing_coverage_rows(&self) -> Vec<AuditFinding> {
        self.report
            .missing_coverage
            .iter()
            .map(|missing| {
                let fingerprint = serde_json::json!([
                    "missing_coverage",
                    missing.owner,
                    missing.type_name,
                    missing.state.as_str(),
                    missing.collection,
                ]);
                let (subject, attribution) = self.subject_for(Some(missing.owner.as_str()));
                self.finding(RowSpec {
                    code: "content_audit_missing_coverage".into(),
                    severity: Severity::Warning,
                    subject,
                    attribution,
                    fingerprint,
                    summary: format!(
                        "boris-content-audit missing coverage: {} has no required {} coverage in {} ({}). {CONTENT_AUDIT_AUTHORITY}.",
                        missing.owner,
                        missing.type_name,
                        missing.collection,
                        missing.state.as_str()
                    ),
                    upstream: serde_json::json!({ "missing_coverage": missing }),
                    delta_ids: vec![missing.owner.as_str()],
                })
            })
            .collect()
    }

    fn coverage_rows(&self) -> Vec<AuditFinding> {
        let mut rows = Vec::new();
        for record in &self.report.records {
            let Some(coverage) = &record.coverage else {
                continue;
            };
            for item in coverage {
                let projected = match item.state {
                    CoverageState::PresentEmpty => {
                        Some(("content_audit_coverage_present_empty", "present but empty"))
                    }
                    CoverageState::PresentPlaceholder => Some((
                        "content_audit_coverage_present_placeholder",
                        "placeholder-only",
                    )),
                    CoverageState::Unknown(_) => {
                        Some(("content_audit_coverage_unknown", "an unknown state"))
                    }
                    CoverageState::Missing
                    | CoverageState::PresentSubstantive
                    | CoverageState::AmbiguousMapping
                    | CoverageState::Malformed => None,
                };
                let Some((code, state_copy)) = projected else {
                    continue;
                };
                let canonical = record.id.as_deref();
                let fingerprint = serde_json::json!([
                    "coverage",
                    canonical,
                    item.type_name,
                    item.state.as_str(),
                    record.collection,
                ]);
                let (subject, attribution) = self.subject_for(canonical);
                let name = canonical.unwrap_or(record.source_path.as_str());
                rows.push(self.finding(RowSpec {
                    code: code.into(),
                    severity: Severity::Warning,
                    subject,
                    attribution,
                    fingerprint,
                    summary: format!(
                        "boris-content-audit coverage for {} in {} is {} for {}. {CONTENT_AUDIT_AUTHORITY}.",
                        item.type_name,
                        name,
                        state_copy,
                        item.state.as_str()
                    ),
                    upstream: serde_json::json!({
                        "record_id": record.id,
                        "collection": record.collection,
                        "coverage": item,
                    }),
                    delta_ids: canonical.into_iter().collect(),
                }));
            }
        }
        rows
    }

    fn alignment_rows(&self) -> Vec<AuditFinding> {
        let exception_mentions = self.exception_mentions();
        self.report
            .alignment
            .records
            .iter()
            .filter_map(|alignment| {
                if alignment.status == AlignmentStatus::Mapped {
                    return None;
                }
                let orphan = alignment.status == AlignmentStatus::Orphan;
                if !orphan && exception_mentions.contains(alignment.id.as_str()) {
                    return None;
                }
                let fingerprint = serde_json::json!([
                    "alignment",
                    alignment.id,
                    alignment.status.as_str(),
                    alignment.owner,
                ]);
                let (subject, attribution) = self.subject_for(Some(alignment.id.as_str()));
                let severity = match alignment.status {
                    AlignmentStatus::Orphan | AlignmentStatus::Unknown(_) => Severity::Warning,
                    AlignmentStatus::Mapped => return None,
                    AlignmentStatus::Ambiguous
                    | AlignmentStatus::DuplicateMapping
                    | AlignmentStatus::MappingDisagreement
                    | AlignmentStatus::MissingTarget
                    | AlignmentStatus::MalformedRecord => Severity::Error,
                };
                let status = alignment.status.as_str();
                Some(self.finding(RowSpec {
                    code: format!("content_audit_alignment_{status}"),
                    severity,
                    subject,
                    attribution,
                    fingerprint,
                    summary: format!(
                        "boris-content-audit alignment for {} is {}. {CONTENT_AUDIT_AUTHORITY}.",
                        alignment.id, status
                    ),
                    upstream: serde_json::json!({ "alignment": alignment }),
                    delta_ids: vec![alignment.id.as_str()],
                }))
            })
            .collect()
    }

    fn empty_population_row(&self) -> AuditFinding {
        let fingerprint = serde_json::json!(["empty_population"]);
        self.finding(RowSpec {
            code: EMPTY_POPULATION_CODE.into(),
            severity: Severity::Warning,
            subject: self.artifact_subject(REPORT_SUBJECT),
            attribution: Attribution::ReportScope,
            fingerprint,
            summary: format!(
                "boris-content-audit produced a zero-population report: zero expected coverage entries means the report cannot establish clean content. {CONTENT_AUDIT_AUTHORITY}."
            ),
            upstream: serde_json::json!({
                "coverage_expected": self.report.coverage_overall.expected,
                "records_discovered": self.report.totals.records_discovered,
            }),
            delta_ids: Vec::new(),
        })
    }

    fn exception_mentions(&self) -> BTreeSet<&'a str> {
        let mut out = BTreeSet::new();
        for exception in &self.report.exceptions {
            out.insert(exception.subject.as_str());
            out.extend(
                exception
                    .participants
                    .iter()
                    .map(|participant| participant.id.as_str()),
            );
        }
        out
    }

    fn finding(&self, spec: RowSpec<'_>) -> AuditFinding {
        let target_hash = fingerprint_hash(&spec.fingerprint);
        let mut detail = self.base_detail(spec.attribution);
        detail.insert(
            "upstream".into(),
            serde_json::json!({ "row": spec.upstream }),
        );
        if let Some(delta_rows) = self.delta_rows_for(&spec.delta_ids) {
            detail.insert("delta_rows".into(), delta_rows);
        }
        AuditFinding {
            pack: CONTENT_AUDIT_PACK.into(),
            finding: cv_core::rules::Finding {
                key: DedupKey {
                    code: spec.code.clone(),
                    subject: spec.subject.clone(),
                    target_hash,
                },
                code: spec.code,
                tier: AuthorityTier::Heuristic,
                severity: spec.severity,
                status: CheckStatus::Failed,
                subject: spec.subject,
                evidence: cv_core::rules::Evidence {
                    summary: spec.summary,
                    detail: Some(serde_json::Value::Object(detail)),
                },
                fix: Some(cv_core::rules::FixIt {
                    description: "Inspect the cited content, policy, and report evidence; boris-content-audit does not offer automatic mutation.".into(),
                    replacement: None,
                }),
                lifecycle: FindingLifecycle::Open,
            },
        }
    }

    fn base_detail(&self, attribution: Attribution) -> serde_json::Map<String, serde_json::Value> {
        let mut detail = serde_json::Map::new();
        insert(&mut detail, "authority", CONTENT_AUDIT_AUTHORITY);
        insert(&mut detail, "attribution", attribution.as_str());
        insert(&mut detail, "attribution_detail", attribution.detail());
        insert(&mut detail, "run_id", &self.run.run_id);
        insert(&mut detail, "evidence_path", &self.run.evidence_path);
        insert(
            &mut detail,
            "tool",
            serde_json::json!({
                "id": self.report.tool.id,
                "version": self.report.tool.version,
                "release_id": self.report.tool.release_id,
                "boris_grammar_pin": self.report.tool.boris_grammar_pin,
            }),
        );
        insert(&mut detail, "mode", self.report.mode.as_str());
        insert(&mut detail, "page_family", self.report.page_family.as_str());
        insert(
            &mut detail,
            "source_root_label",
            &self.report.source_root_label,
        );
        insert(&mut detail, "source_revision", &self.report.source_revision);
        insert(&mut detail, "policy_digest", &self.report.policy_digest);
        insert(
            &mut detail,
            "collection_filter",
            &self.report.collection_filter,
        );
        insert(
            &mut detail,
            "scope",
            serde_json::json!({
                "type": self.report.scope.type_name.as_str(),
                "totals": self.report.scope.totals.as_str(),
                "collections": self.report.scope.collections,
                "note": self.report.scope.note,
            }),
        );
        insert(&mut detail, "population", self.population.json());
        insert(&mut detail, "latest_population", self.population.json());
        insert(
            &mut detail,
            "staleness",
            staleness_json(&self.run.staleness),
        );
        insert(&mut detail, "delta_basis", self.delta_basis_json());
        detail
    }

    fn delta_basis_json(&self) -> serde_json::Value {
        let delta = self.report.delta.as_ref();
        serde_json::json!({
            "present": delta.is_some_and(|d| d.present),
            "previous_schema_version": delta.map(|d| d.previous_schema_version),
            "previous_policy_digest": delta.map(|d| d.previous_policy_digest.as_str()),
            "previous_run_id": self.run.delta_basis.previous_run_id,
            "previous_report_path": self.run.delta_basis.previous_report_path,
        })
    }

    fn delta_rows_for(&self, ids: &[&str]) -> Option<serde_json::Value> {
        let delta = self.report.delta.as_ref()?;
        if !delta.present || delta.previous_policy_digest != self.report.policy_digest {
            return None;
        }
        let rows: Vec<_> = delta
            .changes
            .iter()
            .filter(|row| {
                matches!(
                    row.kind,
                    DeltaKind::CoverageChanged
                        | DeltaKind::MappingChanged
                        | DeltaKind::NewlyOrphaned
                ) && row.record_id.as_deref().is_some_and(|id| ids.contains(&id))
            })
            .map(|row| serde_json::to_value(row).expect("delta row serialization cannot fail"))
            .collect();
        (!rows.is_empty()).then_some(serde_json::Value::Array(rows))
    }
}

struct RowSpec<'a> {
    code: String,
    severity: Severity,
    subject: NounId,
    attribution: Attribution,
    fingerprint: serde_json::Value,
    summary: String,
    upstream: serde_json::Value,
    delta_ids: Vec<&'a str>,
}

pub(crate) fn project_content_audit(run: &ContentAuditCompleteRun) -> ContentAuditProjection {
    let projector = Projector::new(run);
    ContentAuditProjection {
        population_key: projector.population.key.clone(),
        zero_population: run.report.coverage_overall.expected == 0,
        findings: projector.rows(),
    }
}

type ExceptionShape = (String, String, Vec<(String, String)>);

fn exception_shape(exception: &cv_contracts::content_audit::ExceptionV2) -> ExceptionShape {
    let mut participants: Vec<_> = exception
        .participants
        .iter()
        .map(|participant| (participant.role.clone(), participant.id.clone()))
        .collect();
    participants.sort();
    (
        exception.rule_id.as_str().into(),
        exception.subject.clone(),
        participants,
    )
}

fn dedup_rows(rows: Vec<AuditFinding>) -> Vec<AuditFinding> {
    let mut seen = BTreeSet::new();
    rows.into_iter()
        .filter(|row| seen.insert(super::key_id(&row.finding.key)))
        .collect()
}

fn fingerprint_hash<T: Serialize>(value: &T) -> Hash {
    let bytes = serde_json::to_vec(value).expect("fingerprint serialization cannot fail");
    cv_rules::sha256(&bytes)
}

fn insert<T: Serialize>(map: &mut serde_json::Map<String, serde_json::Value>, key: &str, value: T) {
    map.insert(
        key.into(),
        serde_json::to_value(value).expect("evidence metadata serialization cannot fail"),
    );
}

fn staleness_json(staleness: &ContentAuditStaleness) -> serde_json::Value {
    match staleness {
        ContentAuditStaleness::Current => serde_json::json!("current"),
        ContentAuditStaleness::Stale { reason } => serde_json::json!({
            "state": "stale",
            "reason": reason,
        }),
        ContentAuditStaleness::Unknown => serde_json::json!("unknown"),
    }
}

//! Versioned mirrors of `boris-content-audit` generic source-audit artifacts.
//!
//! These types deserialize evidence emitted by the pinned upstream tool. They
//! deliberately do not implement matching, indexing, population, comparison,
//! or editorial semantics. Additive object fields survive in `extra`; unknown
//! enum values decode as typed `Unknown` values so a newer emitter remains
//! visible at the boundary.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

type Extra = serde_json::Map<String, serde_json::Value>;

pub const FINDINGS_FORMAT: &str = "boris-content-audit-findings";
pub const BASELINE_FORMAT: &str = "boris-content-audit-baseline";
pub const RUN_COST_FORMAT: &str = "boris-content-audit-run-cost";
pub const SCHEMA_VERSION: u32 = 1;
pub const TOOL_RELEASE_PREFIX: &str = "boris-content-audit/";

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+,
            Unknown(String),
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $wire),+,
                    Self::Unknown(s) => s,
                }
            }

            pub fn is_unknown(&self) -> bool {
                matches!(self, Self::Unknown(_))
            }

            fn from_name(s: String) -> Self {
                match s.as_str() {
                    $($wire => Self::$variant),+,
                    _ => Self::Unknown(s),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                String::deserialize(d).map(Self::from_name)
            }
        }
    };
}

string_enum!(PageFamily {
    Markdown => "markdown",
    Textile => "textile",
    Cooklang => "cooklang",
});

string_enum!(SourceAuditSeverity {
    Error => "error",
    Warning => "warning",
    Info => "info",
});

string_enum!(SubjectKind {
    Passage => "passage",
    Sentence => "sentence",
    Literal => "literal",
    Character => "character",
    Population => "population",
    Outline => "outline",
    Phrase => "phrase",
    Placeholder => "placeholder",
    PassagePair => "passage_pair",
    LinkTarget => "link_target",
    Feature => "feature",
});

string_enum!(PopulationRole {
    Standalone => "standalone",
    Embedded => "embedded",
});

string_enum!(PopulationStatus {
    Resolved => "resolved",
    Ambiguous => "ambiguous",
    Unresolved => "unresolved",
});

string_enum!(PopulationReason {
    ConflictingHosts => "conflicting_hosts",
    DuplicateStandaloneId => "duplicate_standalone_id",
    DuplicateHostId => "duplicate_host_id",
    MissingHost => "missing_host",
    HostOutOfScope => "host_out_of_scope",
});

string_enum!(PopulationCopy {
    Exact => "exact",
    FormattingDiffers => "formatting_differs",
    Diverged => "diverged",
    NotLocated => "not_located",
    ComparisonLimit => "comparison_limit",
});

string_enum!(DivergenceKind {
    FormattingDiffers => "formatting_differs",
    TextDiffers => "text_differs",
    MissingFromEmbedded => "missing_from_embedded",
    ExtraInEmbedded => "extra_in_embedded",
});

string_enum!(EvidenceKind {
    Mapping => "mapping",
    Parent => "parent",
    Relation => "relation",
});

string_enum!(BaselineRuleStatus {
    Same => "same",
    Renamed => "renamed",
    Continued => "continued",
    InstanceChanged => "instance_changed",
    Added => "added",
    Removed => "removed",
});

string_enum!(BaselineClass {
    Introduced => "introduced",
    Unchanged => "unchanged",
    EvidenceChanged => "evidence_changed",
    NoLongerObserved => "no_longer_observed",
    ExcludedByRulepack => "excluded_by_rulepack",
    RuleInstanceChanged => "rule_instance_changed",
    RuleAdded => "rule_added",
    BeyondFindingCap => "beyond_finding_cap",
});

/// A sha256 digest in upstream's canonical `sha256:<64 lowercase hex>` form.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sha256Digest(pub String);

impl Sha256Digest {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn parse(value: String) -> Result<Self, String> {
        let hex = value
            .strip_prefix("sha256:")
            .ok_or_else(|| "digest does not start with sha256:".to_string())?;
        if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("digest is not 64 lowercase hexadecimal characters".into());
        }
        Ok(Self(value))
    }
}

impl std::fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Sha256Digest {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Sha256Digest {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = String::deserialize(d)?;
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

/// Why a generic source-audit artifact did not decode at the contract boundary.
#[derive(Debug)]
pub enum SourceAuditDecodeError {
    Json(serde_json::Error),
    UnknownFormat {
        document: &'static str,
        format: String,
    },
    UnsupportedSchemaVersion {
        document: &'static str,
        format: String,
        found: u64,
        supported: u32,
    },
    UnknownToolFamily {
        document: &'static str,
        field: &'static str,
        value: String,
    },
    InconsistentToolProvenance {
        document: &'static str,
        version: String,
        release_id: String,
    },
    InvalidDocument(&'static str, String),
}

impl std::fmt::Display for SourceAuditDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => write!(f, "source-audit artifact is not valid: {e}"),
            Self::UnknownFormat { document, format } => {
                write!(
                    f,
                    "{document} format {format:?} is not the expected artifact family"
                )
            }
            Self::UnsupportedSchemaVersion {
                document,
                format,
                found,
                supported,
            } => write!(
                f,
                "{document} {format} schema_version {found} is not supported (known: {supported})"
            ),
            Self::UnknownToolFamily {
                document,
                field,
                value,
            } => write!(
                f,
                "{document} tool provenance field {field} {value:?} is not in the boris-content-audit family"
            ),
            Self::InconsistentToolProvenance {
                document,
                version,
                release_id,
            } => write!(
                f,
                "{document} tool.release_id {release_id:?} does not match tool.version {version:?}"
            ),
            Self::InvalidDocument(document, detail) => {
                write!(f, "{document} is malformed: {detail}")
            }
        }
    }
}

impl std::error::Error for SourceAuditDecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for SourceAuditDecodeError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

#[derive(Deserialize)]
struct Header {
    format: String,
    schema_version: u64,
}

fn decode_keyed<T: DeserializeOwned>(
    document: &'static str,
    format: &'static str,
    bytes: &[u8],
) -> Result<T, SourceAuditDecodeError> {
    let header: Header = serde_json::from_slice(bytes)?;
    if header.format != format {
        return Err(SourceAuditDecodeError::UnknownFormat {
            document,
            format: header.format,
        });
    }
    if header.schema_version != u64::from(SCHEMA_VERSION) {
        return Err(SourceAuditDecodeError::UnsupportedSchemaVersion {
            document,
            format: header.format,
            found: header.schema_version,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(serde_json::from_slice(bytes)?)
}

fn validate_tool(document: &'static str, tool: &ToolRelease) -> Result<(), SourceAuditDecodeError> {
    if !tool.release_id.starts_with(TOOL_RELEASE_PREFIX) {
        return Err(SourceAuditDecodeError::UnknownToolFamily {
            document,
            field: "tool.release_id",
            value: tool.release_id.clone(),
        });
    }
    let expected = format!("{TOOL_RELEASE_PREFIX}{}", tool.version);
    if tool.release_id != expected {
        return Err(SourceAuditDecodeError::InconsistentToolProvenance {
            document,
            version: tool.version.clone(),
            release_id: tool.release_id.clone(),
        });
    }
    Ok(())
}

fn required_nullable<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolRelease {
    pub release_id: String,
    pub version: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceDescriptor {
    pub content_root: String,
    pub page_family: PageFamily,
    #[serde(deserialize_with = "required_nullable")]
    pub revision: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RulePackDescriptor {
    pub pack_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_version: Option<String>,
    pub schema_version: u32,
    pub digest: Sha256Digest,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputRefusal {
    pub path: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InspectionIssue {
    pub path: String,
    pub issues: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inputs {
    pub discovered: u64,
    pub audited: u64,
    pub inspected: u64,
    pub discovery_truncated: bool,
    pub corpus_truncated: bool,
    pub corpus_digest: Sha256Digest,
    #[serde(default)]
    pub not_inspected_count: u64,
    #[serde(default)]
    pub not_inspected: Vec<InputRefusal>,
    #[serde(default)]
    pub skipped_entry_count: u64,
    #[serde(default)]
    pub skipped_entries: Vec<InputRefusal>,
    #[serde(default)]
    pub inspection_issue_count: u64,
    #[serde(default)]
    pub inspection_issues: Vec<InspectionIssue>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitReached {
    pub bound: String,
    pub count: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleRun {
    pub id: String,
    pub module: String,
    pub module_version: u32,
    pub instance_digest: Sha256Digest,
    pub severity: SourceAuditSeverity,
    pub blocking_intent: bool,
    pub finding_count: u64,
    pub candidate_count: u64,
    pub findings_truncated: bool,
    #[serde(default)]
    pub excluded_sources: u64,
    #[serde(default)]
    pub stale_exclusions: Vec<String>,
    #[serde(default)]
    pub limits_reached: Vec<LimitReached>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindingsSummary {
    pub findings: u64,
    pub blocking_intent_findings: u64,
    pub truncated_rules: u64,
    #[serde(default)]
    pub excepted_findings: u64,
    #[serde(default)]
    pub unmatched_exceptions: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subject {
    pub kind: SubjectKind,
    pub text: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Membership {
    pub population_id: String,
    pub role: PopulationRole,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Exact source navigation for one physical occurrence in the original bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceLocation {
    pub path: String,
    #[serde(deserialize_with = "required_nullable")]
    pub record_id: Option<String>,
    pub collection: String,
    pub block: String,
    pub section: Vec<String>,
    pub byte_start: u64,
    pub byte_end: u64,
    pub line_start: u64,
    pub line_end: u64,
    pub column: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Occurrence {
    #[serde(flatten)]
    pub location: SourceLocation,
    #[serde(default)]
    pub memberships: Vec<Membership>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DistributionRow {
    pub collection: String,
    pub occurrences: u64,
    pub records: u64,
    pub inspected_bytes: u64,
    pub per_million_bytes: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopulationFindingStatus {
    pub population_id: String,
    pub status: PopulationStatus,
    #[serde(deserialize_with = "required_nullable")]
    pub reason: Option<PopulationReason>,
    #[serde(deserialize_with = "required_nullable")]
    pub copy: Option<PopulationCopy>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Divergence {
    pub kind: DivergenceKind,
    #[serde(deserialize_with = "required_nullable")]
    pub standalone: Option<SourceLocation>,
    #[serde(deserialize_with = "required_nullable")]
    pub embedded: Option<SourceLocation>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NearMatch {
    pub side: String,
    pub words: u64,
    #[serde(flatten)]
    pub location: SourceLocation,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExceptionRef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One upstream finding. Module-specific keys remain additive evidence in
/// `extra` when they are not part of the shared navigation/envelope surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceFinding {
    pub finding_id: Sha256Digest,
    pub rule_id: String,
    pub module: String,
    pub module_version: u32,
    pub rule_instance_digest: Sha256Digest,
    pub severity: SourceAuditSeverity,
    pub blocking_intent: bool,
    pub subject: Subject,
    pub measurements: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distribution: Option<Vec<DistributionRow>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub population: Option<PopulationFindingStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divergence_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divergences_listed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divergences: Option<Vec<Divergence>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches_listed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<Vec<NearMatch>>,
    pub occurrence_count: u64,
    pub occurrences_listed: u64,
    pub occurrences: Vec<Occurrence>,
    #[serde(default, deserialize_with = "required_nullable")]
    pub exception: Option<ExceptionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_digest: Option<Sha256Digest>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewedException {
    pub id: String,
    pub rule_id: String,
    pub finding_id: Sha256Digest,
    pub matched: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopyCounts {
    pub exact: u64,
    pub formatting_differs: u64,
    pub diverged: u64,
    pub not_located: u64,
    pub comparison_limit: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopulationDeclarationSummary {
    pub id: String,
    pub standalone_records: u64,
    pub populations: u64,
    pub resolved: u64,
    pub ambiguous: u64,
    pub unresolved: u64,
    pub copies: CopyCounts,
    pub stale_mapping_count: u64,
    pub stale_mappings: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopulationEvidence {
    pub kind: EvidenceKind,
    pub host_id: String,
    #[serde(deserialize_with = "required_nullable")]
    pub declared_by: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub relation: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopulationMember {
    pub role: PopulationRole,
    pub path: String,
    #[serde(deserialize_with = "required_nullable")]
    pub record_id: Option<String>,
    pub collection: String,
    pub blocks: u64,
    pub section: Vec<String>,
    pub byte_start: u64,
    pub byte_end: u64,
    pub line_start: u64,
    pub line_end: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogicalPopulation {
    pub population_id: String,
    pub status: PopulationStatus,
    #[serde(deserialize_with = "required_nullable")]
    pub reason: Option<PopulationReason>,
    #[serde(deserialize_with = "required_nullable")]
    pub copy: Option<PopulationCopy>,
    pub declaration: String,
    pub standalone_id: String,
    #[serde(deserialize_with = "required_nullable")]
    pub measurements: Option<serde_json::Map<String, serde_json::Value>>,
    pub evidence: Vec<PopulationEvidence>,
    pub members: Vec<PopulationMember>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Populations {
    pub declarations: Vec<PopulationDeclarationSummary>,
    pub population_count: u64,
    pub populations_listed: u64,
    pub list: Vec<LogicalPopulation>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineProvenance {
    pub release_id: String,
    pub findings_revision: u32,
    pub inspection_semantics: u32,
    pub modules: Vec<serde_json::Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindingsProvenance {
    pub catalog_digest: Sha256Digest,
    pub content_digest: Sha256Digest,
    pub rule_pack_digest: Sha256Digest,
    pub engine: EngineProvenance,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `findings.v1.json`. Addition-compatible revision keys are optional only
/// where upstream added them after the initial revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindingsV1 {
    pub format: String,
    pub schema_version: u32,
    pub tool: ToolRelease,
    pub invocation: String,
    pub source: SourceDescriptor,
    pub rule_pack: RulePackDescriptor,
    pub inputs: Inputs,
    pub indexes: Vec<String>,
    pub bounds: serde_json::Map<String, serde_json::Value>,
    pub rules: Vec<RuleRun>,
    pub summary: FindingsSummary,
    pub findings: Vec<SourceFinding>,
    #[serde(default)]
    pub exceptions: Vec<ReviewedException>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub populations: Option<Populations>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<FindingsProvenance>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl FindingsV1 {
    pub fn decode(bytes: &[u8]) -> Result<Self, SourceAuditDecodeError> {
        const DOCUMENT: &str = "findings.v1.json";
        let doc: Self = decode_keyed(DOCUMENT, FINDINGS_FORMAT, bytes)?;
        validate_tool(DOCUMENT, &doc.tool)?;
        if let Some(provenance) = &doc.provenance
            && provenance.engine.release_id != doc.tool.release_id
        {
            return Err(SourceAuditDecodeError::InvalidDocument(
                DOCUMENT,
                "provenance.engine.release_id does not match tool.release_id".into(),
            ));
        }
        for (index, finding) in doc.findings.iter().enumerate() {
            if finding.occurrences_listed as usize != finding.occurrences.len() {
                return Err(SourceAuditDecodeError::InvalidDocument(
                    DOCUMENT,
                    format!(
                        "findings[{index}].occurrences_listed does not equal the listed occurrence count"
                    ),
                ));
            }
            if finding.occurrences_listed > finding.occurrence_count {
                return Err(SourceAuditDecodeError::InvalidDocument(
                    DOCUMENT,
                    format!("findings[{index}].occurrences_listed exceeds occurrence_count"),
                ));
            }
        }
        Ok(doc)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineSide {
    pub release_id: String,
    #[serde(deserialize_with = "required_nullable")]
    pub revision: Option<String>,
    pub rule_pack: BaselineRulePack,
    pub catalog_digest: Sha256Digest,
    pub content_digest: Sha256Digest,
    pub findings: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineRulePack {
    pub pack_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_version: Option<String>,
    pub digest: Sha256Digest,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangedInputs {
    pub engine: bool,
    pub rule_pack: bool,
    pub catalog: bool,
    pub content: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineRule {
    pub status: BaselineRuleStatus,
    #[serde(deserialize_with = "required_nullable")]
    pub continuity: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub rule_id: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub previous_rule_id: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub instance_digest: Option<Sha256Digest>,
    #[serde(deserialize_with = "required_nullable")]
    pub previous_instance_digest: Option<Sha256Digest>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContinuityDeclaration {
    pub id: String,
    pub rule_id: String,
    pub from_instance_digest: Sha256Digest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub matched: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineSummary {
    pub introduced: u64,
    pub unchanged: u64,
    pub evidence_changed: u64,
    pub no_longer_observed: u64,
    pub excluded_by_rulepack: u64,
    pub rule_instance_changed: u64,
    pub rule_added: u64,
    pub beyond_finding_cap: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasurementDelta {
    pub name: String,
    #[serde(deserialize_with = "required_nullable")]
    pub previous: Option<i64>,
    #[serde(deserialize_with = "required_nullable")]
    pub current: Option<i64>,
    pub delta: i64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DistributionDeltaValue {
    #[serde(deserialize_with = "required_nullable")]
    pub previous: Option<i64>,
    #[serde(deserialize_with = "required_nullable")]
    pub current: Option<i64>,
    pub delta: i64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DistributionDelta {
    pub collection: String,
    pub occurrences: DistributionDeltaValue,
    pub records: DistributionDeltaValue,
    pub inspected_bytes: DistributionDeltaValue,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevisionComposition {
    pub measurements: Vec<MeasurementDelta>,
    pub distribution: Vec<DistributionDelta>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One factual baseline row. It is evidence for Capture Vector lifecycle
/// ownership, not a lifecycle decision made by the auditor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineFinding {
    #[serde(rename = "class")]
    pub class: BaselineClass,
    #[serde(deserialize_with = "required_nullable")]
    pub rule_id: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub previous_rule_id: Option<String>,
    pub subject: Subject,
    #[serde(deserialize_with = "required_nullable")]
    pub finding_id: Option<Sha256Digest>,
    #[serde(deserialize_with = "required_nullable")]
    pub previous_finding_id: Option<Sha256Digest>,
    #[serde(deserialize_with = "required_nullable")]
    pub evidence_digest: Option<Sha256Digest>,
    #[serde(deserialize_with = "required_nullable")]
    pub previous_evidence_digest: Option<Sha256Digest>,
    #[serde(deserialize_with = "required_nullable")]
    pub continuity: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub composition: Option<RevisionComposition>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `baseline.v1.json`: upstream factual delta between two findings documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineV1 {
    pub format: String,
    pub schema_version: u32,
    pub tool: ToolRelease,
    pub invocation: String,
    pub previous: BaselineSide,
    pub current: BaselineSide,
    pub changed: ChangedInputs,
    pub rules: Vec<BaselineRule>,
    pub continuity: Vec<ContinuityDeclaration>,
    pub summary: BaselineSummary,
    pub findings: Vec<BaselineFinding>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl BaselineV1 {
    pub fn decode(bytes: &[u8]) -> Result<Self, SourceAuditDecodeError> {
        const DOCUMENT: &str = "baseline.v1.json";
        let doc: Self = decode_keyed(DOCUMENT, BASELINE_FORMAT, bytes)?;
        validate_tool(DOCUMENT, &doc.tool)?;
        if doc.previous.release_id != doc.tool.release_id
            || doc.current.release_id != doc.tool.release_id
        {
            return Err(SourceAuditDecodeError::InvalidDocument(
                DOCUMENT,
                "previous/current release_id does not match tool.release_id".into(),
            ));
        }
        Ok(doc)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunVolume {
    pub sources: u64,
    pub inspected: u64,
    pub source_bytes: u64,
    pub rules: u64,
    pub findings: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub previous_findings: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunCostTotal {
    pub wall_ns: u64,
    pub cpu_ns: u64,
    pub alloc_bytes: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub peak_rss_bytes: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunCostPhase {
    pub kind: String,
    pub name: String,
    pub wall_ns: u64,
    pub cpu_ns: u64,
    pub alloc_bytes: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub peak_rss_bytes: Option<u64>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunCostModule {
    pub module: String,
    pub rules: u64,
    pub wall_ns: u64,
    pub cpu_ns: u64,
    pub alloc_bytes: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunCostIndex {
    pub index: String,
    pub builds: u64,
    pub consumers: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `run-cost.v1.json`, the noncanonical per-run manifest. Timings are evidence
/// about one execution only and are never part of finding identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunCostV1 {
    pub format: String,
    pub schema_version: u32,
    pub canonical: bool,
    pub tool: ToolRelease,
    pub volume: RunVolume,
    pub total: RunCostTotal,
    pub phases: Vec<RunCostPhase>,
    #[serde(default)]
    pub modules: Vec<RunCostModule>,
    #[serde(default)]
    pub indexes: Vec<RunCostIndex>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl RunCostV1 {
    pub fn decode(bytes: &[u8]) -> Result<Self, SourceAuditDecodeError> {
        const DOCUMENT: &str = "run-cost.v1.json";
        let doc: Self = decode_keyed(DOCUMENT, RUN_COST_FORMAT, bytes)?;
        validate_tool(DOCUMENT, &doc.tool)?;
        if doc.canonical {
            return Err(SourceAuditDecodeError::InvalidDocument(
                DOCUMENT,
                "canonical is true for the noncanonical run-cost manifest".into(),
            ));
        }
        Ok(doc)
    }
}
